//! COM avoids shell command parsing, temporary XML files and localization
//! dependencies. Every operation addresses just one known root task name.
use anyhow::Result;
use chrono::{Datelike, Local, NaiveDate, TimeDelta};
use windows::{
    Win32::{
        Foundation::{RPC_E_CHANGED_MODE, VARIANT_FALSE, VARIANT_TRUE},
        System::{Com::*, TaskScheduler::*, Variant::VARIANT},
    },
    core::BSTR,
};

use crate::{
    Instant,
    calendar::{Clock, WallClock},
    platform::Tasks,
    task_xml::RegisteredTask,
};

struct Apartment(bool);

impl Apartment {
    fn enter() -> Result<Self> {
        // SAFETY: if a caller already entered another apartment (e.g. the
        // installer STA), do not change it or balance a call we didn't make.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            return Ok(Self(false));
        }
        hr.ok()?;
        Ok(Self(true))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Connection is thread-local and released first.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub(super) struct Connection {
    folder: ITaskFolder,
    _service: ITaskService,
    _apartment: Apartment,
    account: String,
    sid: String,
}

impl Connection {
    pub fn open() -> Result<Self> {
        let (account, sid) = super::session::identity()?;
        let apartment = Apartment::enter()?;
        let empty = VARIANT::default();
        // SAFETY: no credentials and no remote host are provided. COM objects
        // are dropped before our apartment guard, on the calling thread.
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            service.Connect(&empty, &empty, &empty, &empty)?;
            let folder = service.GetFolder(&BSTR::from("\\"))?;
            Ok(Self {
                folder,
                _service: service,
                _apartment: apartment,
                account,
                sid,
            })
        }
    }

    fn task(&self, name: &str) -> Result<Option<IRegisteredTask>> {
        // SAFETY: the folder is live in the current apartment. Only a genuine
        // ERROR_FILE_NOT_FOUND authorizes creation of a missing task.
        match unsafe { self.folder.GetTask(&BSTR::from(name)) } {
            Ok(task) => Ok(Some(task)),
            Err(e) if e.code().0 as u32 == 0x8007_0002 => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn lookup(&self, name: &str, include_statistics: bool) -> Result<Option<RegisteredTask>> {
        let Some(task) = self.task(name)? else {
            return Ok(None);
        };
        // SAFETY: all property reads use this connection's live COM object.
        unsafe {
            Ok(Some(RegisteredTask {
                xml: String::from_utf16(&task.Xml()?)?,
                state: task.State()?.0,
                enabled: task.Enabled()?.0 != 0,
                next: include_statistics
                    .then(|| task.NextRunTime())
                    .transpose()?
                    .and_then(local_date),
                last_result: include_statistics
                    .then(|| task.LastTaskResult())
                    .transpose()?,
            }))
        }
    }

    fn write(&self, name: &str, task: &RegisteredTask, operation: TASK_CREATION) -> Result<()> {
        let flags = operation.0
            | TASK_IGNORE_REGISTRATION_TRIGGERS.0
            | if task.enabled { 0 } else { TASK_DISABLE.0 };
        let account = VARIANT::from(self.account.as_str());
        let empty = VARIANT::default();
        // SAFETY: parameters live through this call. Only the current user's
        // interactive token is used. There is no "create or replace" fallback.
        unsafe {
            self.folder.RegisterTask(
                &BSTR::from(name),
                &BSTR::from(task.xml.as_str()),
                flags,
                &account,
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )?;
        }
        Ok(())
    }
}

fn local_date(date: f64) -> Option<Instant> {
    if !date.is_finite() || !(1.0..=2_958_466.0).contains(&date) {
        return None;
    }
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let time = epoch.checked_add_signed(TimeDelta::seconds((date * 86_400.0).round() as i64))?;
    if !(1901..=9999).contains(&time.year()) {
        return None;
    }
    WallClock(Local).resolve(time)
}

impl Tasks for Connection {
    fn can_redirect(&self, from: &str, to: &str) -> bool {
        super::install::moved(from, to)
    }
    fn can_import(&self, from: &str, to: &str) -> bool {
        super::install::legacy_to_current(from, to)
    }
    fn can_take_over(&self, from: &str, to: &str) -> bool {
        super::install::portable_to_installed(from, to)
    }

    fn account(&self) -> &str {
        &self.account
    }
    fn sid(&self) -> Option<&str> {
        Some(&self.sid)
    }

    fn v2_ids(&self) -> Result<Vec<uuid::Uuid>> {
        let mut ids = Vec::new();
        // SAFETY: read names only from the current apartment's root collection.
        // Task Scheduler collections are one-based. Do not follow subfolders,
        // access definitions of unrelated tasks or record their names.
        unsafe {
            let entries = self.folder.GetTasks(TASK_ENUM_HIDDEN.0)?;
            for i in 1..=entries.Count()? {
                let task = entries.get_Item(&VARIANT::from(i))?;
                let name = task.Name()?;
                if let Ok(name) = String::from_utf16(&name)
                    && let Some(id) = crate::task_xml::v2_id(&name)
                {
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    }

    fn exists(&self, name: &str) -> Result<bool> {
        Ok(self.task(name)?.is_some())
    }
    fn read(&self, name: &str) -> Result<Option<RegisteredTask>> {
        self.lookup(name, true)
    }
    fn read_for_dispatch(&self, name: &str) -> Result<Option<RegisteredTask>> {
        // No dependency on NextRunTime or LastTaskResult during a callback.
        self.lookup(name, false)
    }

    fn create(&self, name: &str, task: &RegisteredTask) -> Result<()> {
        self.write(name, task, TASK_CREATE)
    }
    fn update(&self, name: &str, task: &RegisteredTask) -> Result<()> {
        self.write(name, task, TASK_UPDATE)
    }

    fn enable(&self, name: &str, enabled: bool) -> Result<()> {
        // SAFETY: caller verified the exact task immediately before use.
        unsafe {
            self.folder
                .GetTask(&BSTR::from(name))?
                .SetEnabled(if enabled { VARIANT_TRUE } else { VARIANT_FALSE })?;
        }
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<()> {
        // SAFETY: caller verified the exact task immediately before use.
        unsafe {
            self.folder.DeleteTask(&BSTR::from(name), 0)?;
        }
        Ok(())
    }
}

/// Parse disabled definitions in memory with Windows' own Task Scheduler
/// serializer. This test never obtains a task folder or an IRegisteredTask.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PowerAction, Recurrence, RegistrationState, Schedule, task_xml};

    #[test]
    fn disabled_xml_roundtrips_in_an_unregistered_com_definition() -> Result<()> {
        let _apartment = Apartment::enter()?;
        // The principal and target are fictitious. No registration, execution,
        // task enumeration or timer operation is part of this test.
        let sid = "S-1-5-21-111111111-222222222-333333333-1001";
        let exe = r"C:\Synthetic Fixture & QA\TentTimer.exe";
        let service: ITaskService =
            unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)? };
        let empty = VARIANT::default();
        unsafe { service.Connect(&empty, &empty, &empty, &empty)? };
        let at: Instant = "2042-01-15T21:15:00+05:45".parse()?;
        for (action, recurrence, following) in [
            (
                PowerAction::Shutdown,
                Recurrence::once(at.date_naive()),
                None,
            ),
            (PowerAction::Restart, Recurrence::daily(), None),
            (
                PowerAction::Sleep,
                Recurrence::weekdays(),
                Some(at + TimeDelta::days(1)),
            ),
            (PowerAction::Wake, Recurrence::once(at.date_naive()), None),
            (PowerAction::Wake, Recurrence::weekends(), None),
        ] {
            let plan = Schedule {
                action,
                name: "Synthetic & <test> · 计划".into(),
                time: at.time(),
                recurrence,
                ..Schedule::default()
            };
            let xml = task_xml(&plan, at, exe, sid, following)?;
            let (head, tail) = xml
                .rsplit_once("<Enabled>true</Enabled>")
                .expect("task settings");
            let mut disabled = format!("{head}<Enabled>false</Enabled>{tail}");
            let marker = crate::migration::mark_staged(&mut disabled)?.unwrap();
            let mut roundtrip = BSTR::new();
            unsafe {
                let definition = service.NewTask(0)?;
                definition.SetXmlText(&BSTR::from(disabled.as_str()))?;
                let settings = definition.Settings()?;
                let mut value = VARIANT_TRUE;
                settings.Enabled(&mut value)?;
                assert_eq!(value, VARIANT_FALSE);
                settings.StartWhenAvailable(&mut value)?;
                assert_eq!(value, VARIANT_FALSE);
                settings.StopIfGoingOnBatteries(&mut value)?;
                assert_eq!(value, VARIANT_FALSE);
                settings.DisallowStartIfOnBatteries(&mut value)?;
                assert_eq!(value, VARIANT_FALSE);
                settings.WakeToRun(&mut value)?;
                assert_eq!(value.0 != 0, action == PowerAction::Wake);
                let mut count = 0;
                definition.Actions()?.Count(&mut count)?;
                assert_eq!(count, 1);
                definition.Triggers()?.Count(&mut count)?;
                assert_eq!(count, if following.is_some() { 2 } else { 1 });
                definition.XmlText(&mut roundtrip)?;
            }
            let task = RegisteredTask {
                xml: String::from_utf16(&roundtrip)?,
                state: 1,
                enabled: false,
                next: None,
                last_result: None,
            };
            assert!(crate::migration::has_marker(&task, &marker), "{}", task.xml);
            let read = task.inspect(&plan, exe, "fixture", Some(sid))?;
            assert_eq!(read.state, RegistrationState::Disabled);
            assert!(read.trigger.is_some_and(|trigger| trigger.matches(&plan)));
            // Emulate a later enabled state solely in a Rust string after COM
            // has released the definition. Validate the canonical XML in full.
            let enabled_copy = RegisteredTask {
                xml: task
                    .xml
                    .replace("<Enabled>false</Enabled>", "<Enabled>true</Enabled>"),
                state: 3,
                enabled: true,
                ..task
            };
            let read = enabled_copy.inspect(&plan, exe, "fixture", Some(sid))?;
            assert_eq!(read.state, RegistrationState::Ready, "{:?}", read.problem);
        }
        Ok(())
    }
}
