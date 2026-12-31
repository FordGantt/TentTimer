//! Registration migration changes the executable and versioned task key.
//! Stage disabled replacements before pausing any original, verify after each
//! write, and compensate only entries still matching the staged definitions.
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use roxmltree::{Document, Node};

use crate::platform::Tasks;
use crate::task_xml::{NS, PRODUCT, RegisteredTask, child, escape, legacy_names, verified_command};
use crate::{Schedule, task_name};

pub(crate) fn same(left: &str, right: &str) -> bool {
    // Match Win32 ordinal path semantics. Full Unicode case conversion can
    // expand one character into several and conflate distinct file names.
    use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
    if left.eq_ignore_ascii_case(right) {
        return true;
    }
    let left: Vec<_> = left.encode_utf16().collect();
    let right: Vec<_> = right.encode_utf16().collect();
    let (Ok(a), Ok(b)) = (i32::try_from(left.len()), i32::try_from(right.len())) else {
        return false;
    };
    unsafe { CompareStringOrdinal(left.as_ptr(), a, right.as_ptr(), b, 1) == CSTR_EQUAL }
}

pub(crate) fn executable(path: &str, product: &str) -> bool {
    let p = Path::new(path);
    let expected = format!("{product}.exe");
    path.len() > 3
        && path.as_bytes()[0].is_ascii_alphabetic()
        && &path.as_bytes()[1..3] == b":\\"
        && !path.contains(['/', '%', '"', '\0'])
        && path[3..]
            .split('\\')
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']) && !part.contains(':'))
        && p.file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(&expected))
}

pub(crate) fn toggle(xml: &str, enabled: bool) -> Result<String> {
    let doc = Document::parse(xml)?;
    let settings = child(doc.root_element(), "Settings").context("missing settings")?;
    let mut text = xml.to_owned();
    if let Some(node) = child(settings, "Enabled") {
        let content = node
            .first_child()
            .filter(Node::is_text)
            .context("invalid Enabled")?;
        text.replace_range(content.range(), if enabled { "true" } else { "false" });
    } else if !enabled {
        let range = settings.range();
        let last = xml[range.clone()]
            .rfind("</")
            .context("malformed Settings")?
            + range.start;
        text.insert_str(last, "<Enabled>false</Enabled>");
    }
    Ok(text)
}

fn rewritten(xml: &str, plan: &Schedule, exe: &str, legacy: bool) -> Result<String> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    let exec = child(root, "Actions")
        .and_then(|n| child(n, "Exec"))
        .context("missing action")?;
    let range = |n: Node<'_, '_>, field| -> Result<_> {
        let node = child(n, field).context("missing task field")?;
        ensure!(node.children().count() == 1, "unexpected task field");
        Ok(node
            .first_child()
            .filter(Node::is_text)
            .context("invalid task field")?
            .range())
    };
    let mut edits = vec![(range(exec, "Command")?, escape(exe))];
    if legacy {
        let info = child(root, "RegistrationInfo").context("missing registration")?;
        edits.push((range(info, "Author")?, PRODUCT.to_owned()));
        if child(info, "URI").is_some() {
            edits.push((range(info, "URI")?, format!(r"\{}", task_name(plan.id))));
        }
    }
    edits.sort_unstable_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut text = xml.to_owned();
    for (range, replacement) in edits {
        text.replace_range(range, &replacement);
    }
    Ok(text)
}

fn same_tree(a: Node<'_, '_>, b: Node<'_, '_>) -> bool {
    if a.tag_name() != b.tag_name()
        || a.attributes().len() != b.attributes().len()
        || a.attributes()
            .any(|attr| b.attribute(attr.name()) != Some(attr.value()))
    {
        return false;
    }
    let mut left = a.children().filter(Node::is_element);
    let mut right = b.children().filter(Node::is_element);
    let mut leaf = true;
    loop {
        match (left.next(), right.next()) {
            (None, None) => return !leaf || a.text() == b.text(),
            (Some(x), Some(y)) if same_tree(x, y) => leaf = false,
            _ => return false,
        }
    }
}

/// For lost RPC acknowledgements the new contents have not yet been read
/// back. Require the entire requested definition, including the run state.
/// Service-generated timestamps and last-result fields are observational.
pub(crate) fn same_definition(expected: &RegisteredTask, actual: &RegisteredTask) -> Result<bool> {
    Ok(expected.enabled == actual.enabled
        && expected.state == actual.state
        && same_tree(
            Document::parse(&expected.xml)?.root_element(),
            Document::parse(&actual.xml)?.root_element(),
        ))
}

fn verify_tree(expected: &str, actual: &str) -> Result<()> {
    let old = Document::parse(expected)?;
    let new = Document::parse(actual)?;
    for field in ["Actions", "Triggers"] {
        let left = child(old.root_element(), field).context("missing original task field")?;
        let right = child(new.root_element(), field).context("missing registered task field")?;
        ensure!(
            same_tree(left, right),
            "task {field} changed during migration"
        );
    }
    Ok(())
}

fn compatible(
    tasks: &dyn Tasks,
    old: &RegisteredTask,
    plan: &Schedule,
    product: &str,
    expected: Option<&str>,
    require_stamp: bool,
) -> Result<String> {
    ensure!(
        old.state == if old.enabled { 3 } else { 1 },
        "task is busy or unavailable"
    );
    let doc = Document::parse(&old.xml)?;
    let root = doc.root_element();
    let (command, trigger) =
        verified_command(root, product, plan.id, tasks.account(), tasks.sid())?;
    ensure!(
        executable(command, product) && expected.is_none_or(|exe| same(command, exe)),
        "different installation"
    );
    ensure!(
        trigger.as_ref().map_or(!require_stamp, |t| t.matches(plan)),
        "stale registration"
    );
    verify_calendar(root)?;
    Ok(command.to_owned())
}

pub(crate) fn verify_calendar(root: Node<'_, '_>) -> Result<()> {
    let settings = child(root, "Settings").context("no settings")?;
    ensure!(
        !crate::task_xml::flag(settings, "StartWhenAvailable", false)?,
        "missed-run catch-up is unsafe during relocation"
    );
    let triggers = child(root, "Triggers").context("no calendar")?;
    ensure!(
        triggers.children().any(|n| n.is_element())
            && triggers
                .children()
                .filter(Node::is_element)
                .all(|n| n.has_tag_name((NS, "CalendarTrigger"))
                    || n.has_tag_name((NS, "TimeTrigger"))),
        "unexpected trigger type"
    );
    Ok(())
}

pub(crate) fn relocate(
    tasks: &dyn Tasks,
    plan: &Schedule,
    old: &RegisteredTask,
    exe: &str,
    explicit: bool,
) -> Result<RegisteredTask> {
    let command = compatible(tasks, old, plan, PRODUCT, None, !explicit)?;
    // Pausing in the application takes precedence over a stale, still active
    // native task. Do not let the latter wake the machine after a handoff.
    let suppress = explicit && !plan.enabled && old.enabled;
    let local = same(&command, exe);
    ensure!(
        executable(exe, PRODUCT)
            && if local {
                suppress
            } else {
                tasks.can_redirect(&command, exe)
                    || (explicit && tasks.can_take_over(&command, exe))
            },
        "different installation"
    );
    let name = task_name(plan.id);
    let mut replacement = RegisteredTask {
        xml: rewritten(&old.xml, plan, exe, false)?,
        ..old.clone()
    };
    if suppress {
        replacement.xml = toggle(&replacement.xml, false)?;
        replacement.enabled = false;
        replacement.state = 1;
    }
    ensure!(
        tasks.read(&name)?.as_ref() == Some(old),
        "task changed before relocation"
    );
    let apply = || -> Result<RegisteredTask> {
        tasks.update(&name, &replacement)?;
        let saved = tasks
            .read(&name)?
            .context("task missing after relocation")?;
        compatible(tasks, &saved, plan, PRODUCT, Some(exe), !explicit)?;
        ensure!(
            saved.enabled == replacement.enabled,
            "task status changed during relocation"
        );
        verify_tree(&replacement.xml, &saved.xml)?;
        Ok(saved)
    };
    match apply() {
        Ok(saved) => Ok(saved),
        Err(error) => {
            // An RPC failure may arrive after the write. Undo only the exact
            // disabled/enabled definition we requested, never a concurrent edit.
            if let Some(now) = tasks.read(&name)?
                && same_definition(&replacement, &now)?
            {
                tasks
                    .update(&name, old)
                    .context("could not undo relocation")?;
            }
            Err(error)
        }
    }
}

/// A disabled create-only registration can commit before the RPC caller
/// receives its result. Data is opaque to Task Scheduler and lets us
/// distinguish our own staged copy from a concurrent create under the same
/// name. Preserve any existing data; in that case a failed create conveys
/// no ownership. Ordinary schedule updates replace this optional marker.
pub(crate) fn mark_staged(xml: &mut String) -> Result<Option<String>> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    if root.children().any(|n| n.has_tag_name((NS, "Data"))) {
        return Ok(None);
    }
    let before = child(root, "Actions")
        .context("missing actions")?
        .range()
        .start;
    let marker = format!("TentTimer:migrate:{}", uuid::Uuid::new_v4().simple());
    xml.insert_str(before, &format!("<Data>{marker}</Data>"));
    Ok(Some(marker))
}

pub(crate) fn has_marker(task: &RegisteredTask, marker: &str) -> bool {
    Document::parse(&task.xml)
        .is_ok_and(|doc| crate::task_xml::value(doc.root_element(), "Data") == Some(marker))
}

struct Move<'a> {
    plan: &'a Schedule,
    product: &'static str,
    from: String,
    to: String,
    source: RegisteredTask,
    target: RegisteredTask,
    marker: Option<String>,
    staged: bool,
    paused: bool,
    retired: bool,
}

impl Move<'_> {
    fn check(
        &self,
        tasks: &dyn Tasks,
        current: bool,
        enabled: Option<bool>,
    ) -> Result<RegisteredTask> {
        let (name, product, expected) = if current {
            (&self.to, PRODUCT, &self.target)
        } else {
            (&self.from, self.product, &self.source)
        };
        let observed = tasks
            .read(name)?
            .context("task disappeared during migration")?;
        compatible(tasks, &observed, self.plan, product, None, false)?;
        ensure!(
            enabled.is_none_or(|value| value == observed.enabled),
            "task status changed during migration"
        );
        if current && let Some(marker) = &self.marker {
            ensure!(has_marker(&observed, marker), "staged task was replaced");
        }
        verify_tree(&expected.xml, &observed.xml)?;
        Ok(observed)
    }

    fn restore(&self, tasks: &dyn Tasks) -> Result<()> {
        if self.retired && tasks.read(&self.from)?.is_none() {
            let copy = RegisteredTask {
                xml: toggle(&self.source.xml, false)?,
                enabled: false,
                state: 1,
                ..self.source.clone()
            };
            tasks.create(&self.from, &copy)?;
        }
        if self.paused || self.retired {
            self.check(tasks, false, None)?;
        }
        if self.staged && tasks.read(&self.to)?.is_some() {
            if self.check(tasks, true, None)?.enabled {
                tasks.enable(&self.to, false)?;
            }
            self.check(tasks, true, Some(false))?;
            tasks.delete(&self.to)?;
            ensure!(
                tasks.read(&self.to)?.is_none(),
                "could not retire staged task"
            );
        }
        // Removing the staged copy can take time. Reverify the legacy
        // definition immediately before re-enabling it.
        if self.paused && !self.check(tasks, false, None)?.enabled {
            tasks.enable(&self.from, true)?;
        }
        if self.paused || self.retired {
            self.check(tasks, false, Some(self.source.enabled))?;
        }
        Ok(())
    }
}

pub(crate) fn migrate(tasks: &dyn Tasks, plans: &[Schedule], exe: &str) -> Result<usize> {
    ensure!(executable(exe, PRODUCT), "invalid migration executable");
    let mut moves = Vec::new();
    let mut redirected = Vec::new();
    for plan in plans {
        let to = task_name(plan.id);
        let mut original = None;
        for (product, from) in legacy_names(plan.id) {
            if let Some(found) = tasks.read(&from)? {
                ensure!(
                    original.is_none(),
                    "multiple legacy registrations for {}",
                    plan.id
                );
                original = Some((product, from, found));
            }
        }
        if let Some(existing) = tasks.read(&to)? {
            ensure!(original.is_none(), "both task names exist for {}", plan.id);
            let old = compatible(tasks, &existing, plan, PRODUCT, None, false)?;
            if !same(&old, exe) {
                ensure!(
                    tasks.can_redirect(&old, exe) || tasks.can_take_over(&old, exe),
                    "another installation owns {}",
                    plan.id
                );
            }
            if !same(&old, exe) || (!plan.enabled && existing.enabled) {
                redirected.push((plan, existing));
            }
            continue;
        }
        let Some((product, from, source)) = original else {
            continue;
        };
        let old = compatible(tasks, &source, plan, product, None, false)?;
        ensure!(
            same(&old, exe) || tasks.can_import(&old, exe) || tasks.can_redirect(&old, exe),
            "unverified legacy installation for {}",
            plan.id
        );
        let mut xml = toggle(&rewritten(&source.xml, plan, exe, true)?, false)?;
        let marker = mark_staged(&mut xml)?;
        let target = RegisteredTask {
            xml,
            enabled: false,
            state: 1,
            ..source.clone()
        };
        moves.push(Move {
            plan,
            product,
            from,
            to,
            source,
            target,
            marker,
            staged: false,
            paused: false,
            retired: false,
        });
    }

    let mut changed = Vec::new();
    let mut stage = || -> Result<()> {
        for step in &mut moves {
            if let Err(error) = tasks.create(&step.to, &step.target) {
                step.staged = step.marker.is_some() && step.check(tasks, true, Some(false)).is_ok();
                return Err(error);
            }
            step.staged = true;
            step.check(tasks, true, Some(false))?;
        }
        for step in &mut moves {
            step.check(tasks, false, Some(step.source.enabled))?;
            if step.source.enabled {
                step.paused = true;
                tasks.enable(&step.from, false)?;
                step.check(tasks, false, Some(false))?;
            }
            if step.source.enabled && step.plan.enabled {
                step.check(tasks, true, Some(false))?;
                tasks.enable(&step.to, true)?;
                step.check(tasks, true, Some(true))?;
            }
        }
        for (plan, original) in &redirected {
            let saved = relocate(tasks, plan, original, exe, true)?;
            changed.push((task_name(plan.id), original, saved));
        }
        for step in &mut moves {
            step.check(tasks, true, Some(step.source.enabled && step.plan.enabled))?;
            step.check(tasks, false, Some(false))?;
            step.retired = true;
            tasks.delete(&step.from)?;
            ensure!(
                tasks.read(&step.from)?.is_none(),
                "legacy task still present"
            );
        }
        Ok(())
    };
    if let Err(error) = stage() {
        let mut failed = false;
        for (name, original, saved) in changed.iter().rev() {
            let undo = || -> Result<()> {
                ensure!(
                    tasks.read(name)?.as_ref() == Some(saved),
                    "relocated task changed"
                );
                tasks.update(name, original)
            };
            failed |= undo().is_err();
        }
        for step in moves.iter().rev().filter(|m| m.staged) {
            failed |= step.restore(tasks).is_err();
        }
        if failed {
            bail!("task migration and rollback failed: {error}");
        }
        return Err(error).context("task migration stopped");
    }
    Ok(moves.len() + changed.len())
}
