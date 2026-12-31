//! UI Automation probes run on bounded MTA workers. Only structural fields are
//! requested; an abandoned probe can never dispatch a pointer or invoke a command.
use super::window::{foreground, hwnd, identity, pid};
use crate::{
    DesktopState, RecordedPoint as Point, RecorderApplication, StopToken,
    engine::{Fault, StepGuard, StepResult},
    interaction::{
        Located, TargetWindow,
        control::{ControlKey, sensitive, stable_id, supported, unique_index, window_restricted},
    },
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tt_scheduler::desktop_state;
use windows::Win32::{
    Foundation::{E_ACCESSDENIED, ERROR_TIMEOUT, HWND, POINT, RPC_E_CALL_REJECTED, RPC_E_TIMEOUT},
    System::{
        Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        Variant::VARIANT,
    },
    UI::Accessibility::*,
};

const TIMEOUT: Duration = Duration::from_secs(2);
static READERS: AtomicUsize = AtomicUsize::new(0);
static INVOKING: AtomicUsize = AtomicUsize::new(0);
const BUSY: Fault = Fault {
    code: "Interaction.Busy",
    uncertain: false,
};
const TARGET: Fault = Fault {
    code: "Interaction.Target",
    uncertain: false,
};
const CONTROL: Fault = Fault {
    code: "Interaction.Control",
    uncertain: false,
};
const RESTRICTED: Fault = Fault {
    code: "Interaction.Restricted",
    uncertain: false,
};

#[cfg(all(test, feature = "native-fixture-test"))]
mod fixture;

impl From<windows::core::Error> for Fault {
    fn from(error: windows::core::Error) -> Self {
        // Only an explicit, fully inspected control miss may try another
        // position. A failing provider has not established a safe surface.
        match error.code() {
            E_ACCESSDENIED => RESTRICTED,
            RPC_E_TIMEOUT | RPC_E_CALL_REJECTED => BUSY,
            code if code.0 as u32 == UIA_E_TIMEOUT || code == ERROR_TIMEOUT.to_hresult() => BUSY,
            _ => TARGET,
        }
    }
}

struct Slot(&'static AtomicUsize);

impl Slot {
    fn take(count: &'static AtomicUsize, limit: usize) -> StepResult<Self> {
        count
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < limit).then_some(n + 1)
            })
            .map(|_| Self(count))
            .map_err(|_| BUSY)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Apartment;
impl Apartment {
    fn init() -> StepResult<Self> {
        // These workers own their COM apartment and all UIA interfaces.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn automation() -> StepResult<IUIAutomation> {
    // The caller has initialized this worker's MTA.
    Ok(unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? })
}

#[derive(Clone)]
struct ProbeGuard {
    cancelled: StopToken,
    deadline: Instant,
}
impl ProbeGuard {
    fn check(&self) -> StepResult<()> {
        if self.cancelled.is_cancelled() || Instant::now() >= self.deadline {
            return Err(BUSY);
        }
        Ok(())
    }
}

pub(super) struct Probe<T> {
    receiver: mpsc::Receiver<StepResult<T>>,
    guard: ProbeGuard,
}

impl<T: Send + 'static> Probe<T> {
    fn spawn(
        slot: Slot,
        task: impl FnOnce(&ProbeGuard) -> StepResult<T> + Send + 'static,
    ) -> StepResult<Self> {
        let guard = ProbeGuard {
            cancelled: StopToken::default(),
            deadline: Instant::now() + TIMEOUT,
        };
        let active = guard.clone();
        let (tx, receiver) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("tt-control-inspection".into())
            .spawn(move || {
                let result = active
                    .check()
                    .and_then(|()| task(&active))
                    .and_then(|value| active.check().map(|()| value));
                drop(slot);
                let _ = tx.send(result);
            })
            .map_err(|_| BUSY)?;
        Ok(Self { receiver, guard })
    }

    pub fn poll(&self) -> Option<StepResult<T>> {
        if self.guard.check().is_err() {
            return Some(Err(BUSY));
        }
        self.poll_captured()
    }

    /// For a captured press the deadline is on identification, not on
    /// mouse-up. The matching result may have finished before a long drag.
    /// Dispatch and surface checks use poll() and require a fresh result.
    pub fn poll_captured(&self) -> Option<StepResult<T>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => self.guard.check().err().map(Err),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(BUSY)),
        }
    }

    pub fn wait(&self, guard: &StepGuard) -> StepResult<T> {
        loop {
            guard.check()?;
            if let Some(result) = self.poll() {
                return result;
            }
            guard.pause(Duration::from_millis(5))?;
        }
    }
}

impl<T> Drop for Probe<T> {
    fn drop(&mut self) {
        self.guard.cancelled.cancel();
    }
}

fn string(s: windows::core::BSTR) -> StepResult<String> {
    String::from_utf16(&s).map_err(|_| RESTRICTED)
}

fn restricted(root: &IUIAutomationElement) -> StepResult<bool> {
    // Inspect metadata only, including for an owning window of a native menu.
    unsafe {
        if root.CurrentIsPassword()?.as_bool() {
            return Ok(true);
        }
        Ok(window_restricted(
            false,
            &string(root.CurrentAutomationId()?)?,
            &string(root.CurrentClassName()?)?,
        ))
    }
}

struct Controls {
    elements: IUIAutomationElementArray,
    keys: Vec<ControlKey>,
}

fn inspect(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
    guard: &ProbeGuard,
) -> StepResult<Controls> {
    guard.check()?;
    if restricted(root)? {
        return Err(RESTRICTED);
    }
    // The cached result is deliberately limited to structural control data.
    // Requesting Name, Value or HelpText could expose personal content.
    unsafe {
        let cache = uia.CreateCacheRequest()?;
        cache.SetTreeScope(TreeScope_Element)?;
        for property in [
            UIA_IsPasswordPropertyId,
            UIA_AutomationIdPropertyId,
            UIA_ClassNamePropertyId,
            UIA_ControlTypePropertyId,
        ] {
            cache.AddProperty(property)?;
        }
        let visible =
            uia.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))?;
        // A hosted process has no recording consent of its own. Refuse the
        // mixed surface before caching identifiers and restrict the cache
        // query as well in case the control tree changes between the calls.
        let owner = uia.CreatePropertyCondition(
            UIA_ProcessIdPropertyId,
            &VARIANT::from(root.CurrentProcessId()?),
        )?;
        let private =
            uia.CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(true))?;
        let denied = uia.CreateOrCondition(&private, &uia.CreateNotCondition(&owner)?)?;
        let unsafe_surface = uia.CreateAndCondition(&visible, &denied)?;
        if root
            .FindAll(TreeScope_Descendants, &unsafe_surface)?
            .Length()?
            != 0
        {
            return Err(RESTRICTED);
        }
        guard.check()?;
        let approved = uia.CreateAndCondition(&visible, &owner)?;
        let elements = root.FindAllBuildCache(TreeScope_Descendants, &approved, &cache)?;
        guard.check()?;
        let count = elements.Length()?;
        if !(0..=2048).contains(&count) {
            return Err(BUSY);
        }
        let mut keys = Vec::with_capacity(count as usize);
        for i in 0..count {
            guard.check()?;
            let item = elements.GetElement(i)?;
            let id = string(item.CachedAutomationId()?)?;
            if window_restricted(
                item.CachedIsPassword()?.as_bool(),
                &id,
                &string(item.CachedClassName()?)?,
            ) {
                return Err(RESTRICTED);
            }
            keys.push(ControlKey {
                kind: item.CachedControlType()?.0,
                id: stable_id(&id).to_owned(),
            });
        }
        Ok(Controls { elements, keys })
    }
}

#[derive(Clone)]
pub(super) struct Query {
    pub window: TargetWindow,
    pub point: Point,
    pub expected: Option<ControlKey>,
    pub wheel: bool,
    pub relocate: bool,
    pub allow_invoke: bool,
}

// Win32 rectangles exclude their right and bottom edges. A point on either
// belongs to the next control, even if rounding landed exactly on the border.
fn inside_control(point: Point, area: windows::Win32::Foundation::RECT) -> StepResult<Point> {
    if area.left >= area.right || area.top >= area.bottom {
        return Err(CONTROL);
    }
    if (area.left..area.right).contains(&point.x) && (area.top..area.bottom).contains(&point.y) {
        return Ok(point);
    }
    let middle = |a: i32, b: i32| (i64::from(a) + (i64::from(b) - i64::from(a)) / 2) as i32;
    Ok(Point {
        x: middle(area.left, area.right),
        y: middle(area.top, area.bottom),
    })
}

impl Query {
    pub fn start(&self) -> StepResult<Probe<Located>> {
        let query = self.clone();
        Probe::spawn(Slot::take(&READERS, 2)?, move |guard| {
            let _apartment = Apartment::init()?;
            // Never transfer a provider object across apartment boundaries.
            query.locate(guard).map(|(found, _)| found)
        })
    }

    fn locate(
        &self,
        guard: &ProbeGuard,
    ) -> StepResult<(Located, Option<IUIAutomationInvokePattern>)> {
        let window = &self.window;
        let mut point = self.point;
        guard.check()?;
        if !window.current() {
            return Err(TARGET);
        }
        let uia = automation()?;
        // The apartment, root, descendants, chosen node and supported pattern
        // are all owned and released by this same worker.
        unsafe {
            let root = uia.ElementFromHandle(HWND(hwnd(window.root)))?;
            let process = window.app.process_id;
            if root.CurrentProcessId()? as u32 != process {
                return Err(TARGET);
            }
            if window.root != window.foreground {
                let owner = uia.ElementFromHandle(HWND(hwnd(window.foreground)))?;
                if owner.CurrentProcessId()? as u32 != process {
                    return Err(TARGET);
                }
                inspect(&uia, &owner, guard)?;
            }
            let controls = inspect(&uia, &root, guard)?;
            if let Some(key) = &self.expected {
                if !key.valid(self.wheel) {
                    return Err(Fault::new("Interaction.Invalid"));
                }
                if self.relocate && !key.id.is_empty() {
                    let index = unique_index(&controls.keys, key)?;
                    let area = controls
                        .elements
                        .GetElement(index as i32)?
                        .CurrentBoundingRectangle()?;
                    point = inside_control(point, area)?;
                }
            }
            guard.check()?;
            let child = window.owns(point).ok_or(TARGET)?;
            if !window.current() {
                return Err(TARGET);
            }
            let mut node = uia.ElementFromPoint(POINT {
                x: point.x,
                y: point.y,
            })?;
            let walker = uia.RawViewWalker()?;
            let mut chosen: Option<(ControlKey, IUIAutomationElement)> = None;
            let mut reached = false;
            for _ in 0..24 {
                guard.check()?;
                if node.CurrentProcessId()? as u32 != process {
                    return Err(TARGET);
                }
                if node.CurrentIsPassword()?.as_bool() {
                    return Err(RESTRICTED);
                }
                let kind = node.CurrentControlType()?.0;
                let id = string(node.CurrentAutomationId()?)?;
                if sensitive(kind, false, &id, &string(node.CurrentClassName()?)?) {
                    return Err(RESTRICTED);
                }
                // A thumb moves during a drag. Verify the slider/scrollbar track instead.
                let track = chosen.as_ref().is_some_and(|(key, _)| key.kind == 50027)
                    && matches!(kind, 50014 | 50015);
                if (chosen.is_none() || track)
                    && supported(kind, self.wheel)
                    && node.CurrentIsEnabled()?.as_bool()
                    && !node.CurrentIsOffscreen()?.as_bool()
                {
                    chosen = Some((
                        ControlKey {
                            kind,
                            id: stable_id(&id).to_owned(),
                        },
                        node.clone(),
                    ));
                }
                if node.CurrentNativeWindowHandle()?.0 == hwnd(window.root)
                    || uia.CompareElements(&node, &root)?.as_bool()
                {
                    reached = true;
                    break;
                }
                node = walker.GetParentElement(&node)?;
            }
            guard.check()?;
            let (key, node) = chosen.ok_or(RESTRICTED)?;
            if !reached {
                return Err(RESTRICTED);
            }
            if self
                .expected
                .as_ref()
                .is_some_and(|expected| expected != &key)
            {
                return Err(CONTROL);
            }
            let index = unique_index(&controls.keys, &key)?;
            if !uia
                .CompareElements(&node, &controls.elements.GetElement(index as i32)?)?
                .as_bool()
            {
                return Err(CONTROL);
            }
            if !window.current() || window.owns(point) != Some(child) {
                return Err(TARGET);
            }
            let eligible =
                self.allow_invoke && self.expected.as_ref().is_some_and(|k| !k.id.is_empty());
            let command = if eligible
                && bool::try_from(
                    &node.GetCurrentPropertyValue(UIA_IsInvokePatternAvailablePropertyId)?,
                )? {
                // If an advertised command becomes unavailable, fail this
                // step. Never turn a provider failure into a mouse click.
                Some(node.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?)
            } else {
                None
            };
            Ok((
                Located {
                    key,
                    point,
                    child,
                    can_invoke: command.is_some(),
                },
                command,
            ))
        }
    }
}

/// Verify the foreground surface before selecting a mouse device. Repeated
/// full checks at gesture time also cover windows that change while recording.
pub(super) fn check_surface(window: TargetWindow) -> StepResult<Probe<()>> {
    Probe::spawn(Slot::take(&READERS, 2)?, move |guard| {
        let _apartment = Apartment::init()?;
        if !window.current() {
            return Err(TARGET);
        }
        let uia = automation()?;
        unsafe {
            let root = uia.ElementFromHandle(HWND(hwnd(window.root)))?;
            if root.CurrentProcessId()? as u32 != window.app.process_id {
                return Err(TARGET);
            }
            inspect(&uia, &root, guard)?;
        }
        guard.check()?;
        if !window.current() {
            return Err(TARGET);
        }
        Ok(())
    })
}

pub(super) fn invocation_pending() -> bool {
    INVOKING.load(Ordering::Acquire) != 0
}

/// A timeout racing with invocation must establish whether dispatch was
/// attempted. An abandoned request never starts later or falls back to a click.
#[derive(Default)]
struct IssueGate(AtomicU8);
impl IssueGate {
    fn issue(&self) -> bool {
        self.0
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
    fn abandon(&self) -> bool {
        self.0.swap(2, Ordering::AcqRel) == 1
    }
}

pub(super) fn invoke_once(query: Query, expected: Located, guard: &StepGuard) -> StepResult<()> {
    let busy = Fault::uncertain("Interaction.Busy");
    let slot = Slot::take(&INVOKING, 1).map_err(|_| busy)?;
    let gate = Arc::new(IssueGate::default());
    let issue = gate.clone();
    let native = guard.clone();
    let operation = Probe::spawn(slot, move |control| {
        let _apartment = Apartment::init()?;
        let (found, command) = query.locate(control)?;
        if found != expected {
            return Err(TARGET);
        }
        let command = command.ok_or(CONTROL)?;
        native.verify()?;
        if !query.window.current() || query.window.owns(found.point) != Some(found.child) {
            return Err(TARGET);
        }
        native.check()?;
        control.check()?;
        if !issue.issue() {
            return Err(BUSY);
        }
        // The single invocation has passed both final capability checks.
        unsafe {
            command.Invoke()?;
        }
        Ok(())
    })?;
    match operation.wait(guard) {
        Ok(()) => Ok(()),
        Err(err) if gate.abandon() => Err(Fault::uncertain(err.code)),
        Err(err) => Err(err),
    }
}

/// UIA focus is a single optional request. Only a later foreground check can
/// complete the step. The worker has a bounded lifetime for issuing the request.
pub(super) fn ask_focus(id: isize, app: RecorderApplication, guard: &StepGuard) -> StepResult<()> {
    let Ok(slot) = Slot::take(&READERS, 2) else {
        return guard.check();
    };
    let native = guard.clone();
    let operation = Probe::spawn(slot, move |control| {
        let _apartment = Apartment::init()?;
        let uia = automation()?;
        unsafe {
            let root = uia.ElementFromHandle(HWND(hwnd(id)))?;
            if root.CurrentProcessId()? as u32 != app.process_id
                || root.CurrentNativeWindowHandle()?.0 != hwnd(id)
                || !root.CurrentIsEnabled()?.as_bool()
                || root.CurrentIsOffscreen()?.as_bool()
                || restricted(&root)?
            {
                return Err(RESTRICTED);
            }
            native.verify()?;
            if desktop_state() != DesktopState::Ready
                || !identity(pid(id)).is_some_and(|check| app.same(&check))
            {
                return Err(TARGET);
            }
            native.check()?;
            control.check()?;
            if foreground() != id {
                root.SetFocus()?;
            }
        }
        Ok(())
    })?;
    // Some providers do not implement SetFocus. Keep waiting for the actual
    // foreground transition without issuing another request.
    let _ = operation.wait(guard);
    guard.check()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_completed_press_remains_ready_during_a_long_drag_but_is_not_a_fresh_playback_probe() {
        let (tx, receiver) = mpsc::sync_channel(1);
        let completed = Probe {
            receiver,
            guard: ProbeGuard {
                cancelled: StopToken::default(),
                deadline: Instant::now(),
            },
        };
        tx.send(Ok(7)).unwrap();
        assert_eq!(completed.poll(), Some(Err(BUSY)));
        assert_eq!(completed.poll_captured(), Some(Ok(7)));
        assert_eq!(completed.poll_captured(), Some(Err(BUSY)));
    }
    #[test]
    fn unavailable_providers_never_mean_a_plain_control_miss() {
        use windows::core::{Error, HRESULT};
        for (code, expected) in [
            (E_ACCESSDENIED, RESTRICTED),
            (RPC_E_TIMEOUT, BUSY),
            (HRESULT(UIA_E_TIMEOUT as i32), BUSY),
            (ERROR_TIMEOUT.to_hresult(), BUSY),
            (HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32), TARGET),
        ] {
            let error = Fault::from(Error::from_hresult(code));
            assert_eq!(error, expected);
            assert_ne!(error, CONTROL);
        }
    }
    #[test]
    fn abandoned_invocation_can_never_start_and_accepted_request_is_issued_once() {
        let before = IssueGate::default();
        assert!(!before.abandon());
        assert!(!before.issue());
        let after = IssueGate::default();
        assert!(after.issue());
        assert!(!after.issue());
        assert!(after.abandon());
        assert!(!after.issue());
    }
    #[test]
    fn relocation_uses_half_open_control_bounds_on_any_display() {
        use windows::Win32::Foundation::RECT;
        let area = RECT {
            left: -9,
            top: 11,
            right: -4,
            bottom: 20,
        };
        let inside = Point { x: -5, y: 19 };
        assert_eq!(inside_control(inside, area).unwrap(), inside);
        for outside in [Point { x: -4, y: 19 }, Point { x: -5, y: 20 }] {
            assert_eq!(
                inside_control(outside, area).unwrap(),
                Point { x: -7, y: 15 }
            );
        }
        assert_eq!(inside_control(inside, RECT::default()), Err(CONTROL));
    }

    #[test]
    fn probe_pool_caps_abandoned_providers() {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let a = Slot::take(&COUNT, 2).unwrap();
        let _b = Slot::take(&COUNT, 2).unwrap();
        assert!(Slot::take(&COUNT, 2).is_err());
        drop(a);
        assert!(Slot::take(&COUNT, 2).is_ok());
    }
}
