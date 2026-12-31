//! Run the interactive uninstaller from a verified temporary image. No silent
//! uninstall mode, arbitrary target parameter or elevated helper is accepted.
use crate::{
    engine::{self, Operation, Outcome, Profile, Progress, Request, Snapshot},
    files::same,
    package::{self, Package, SETUP_NAME},
    registry::Registry,
    shell::{Apartment, Instance, Locations},
    transient::{self, Cleanup, WIZARD},
};
use anyhow::{Context, Result, ensure};
use std::{env, path::Path, sync::Arc};

pub fn apply(
    state: &Snapshot,
    package: &Package,
    request: &Request,
    progress: &mut Progress<'_>,
) -> Result<Outcome> {
    apply_checked(state, package, request, progress, None)
}

fn apply_checked(
    state: &Snapshot,
    package: &Package,
    request: &Request,
    progress: &mut Progress<'_>,
    update: Option<&tt_updates::InstallUpdate>,
) -> Result<Outcome> {
    ensure!(
        request.automatic == update.is_some(),
        "缺少有效的升级交接。"
    );
    let _com = Apartment::enter()?;
    let guard =
        tt_lifecycle::begin_maintenance().context("请先退出托盘中的 TentTimer，再重试。")?;
    if request.action.installing() {
        let current = tt_lifecycle::inspect_profile()?;
        ensure!(
            current.present == state.profile.present
                && current.previous_version == state.profile.previous_version
                && current.schedules == state.profile.schedules
                && current.presets == state.profile.presets,
            "用户数据在安装前发生变化，请重新打开向导确认。"
        );
    }
    let result = engine::perform(
        Registry::user(),
        state,
        package,
        request,
        progress,
        |action, exe| match action {
            Operation::Install(options) => {
                if let Some(update) = update {
                    update.verify_replacement(exe)?;
                }
                tt_lifecycle::prepare_install(options.import, exe)
            }
            Operation::Keep => tt_lifecycle::prepare_uninstall(false, exe),
            Operation::Purge => tt_lifecycle::prepare_uninstall(true, exe),
        },
    )?;
    drop(guard);
    if request.action.installing() {
        transient::clean_previous(&state.locations.temp, package);
    }
    Ok(result)
}

pub fn run(cleanup: &mut Option<Cleanup>) -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if let [command, app, notice] = args.as_slice()
        && command == "--verify-package"
    {
        return package::verify(Path::new(app), Path::new(notice));
    }
    if let [command, installer] = args.as_slice()
        && command == "--verify-uninstaller"
    {
        return package::verify_uninstaller(Path::new(installer));
    }
    if let [command, zip, app] = args.as_slice()
        && command == "--verify-portable"
    {
        return tt_updates::verify_portable(Path::new(zip), Path::new(app));
    }
    // Isolated profiles must never fall through to the real user's uninstall
    // registration or data, even when launching the wizard directly.
    tt_updates::identity::require_user()?;
    let updating = tt_updates::take_installed_update(&args)?;
    let result = run_session(cleanup, &args, updating.as_ref());
    match updating {
        Some(worker) => worker.finish(result),
        None => result,
    }
}

fn run_session(
    cleanup: &mut Option<Cleanup>,
    args: &[std::ffi::OsString],
    updating: Option<&tt_updates::InstallUpdate>,
) -> Result<()> {
    let exe = env::current_exe()?;
    let detached = matches!(args,[arg] if arg==WIZARD);
    ensure!(
        detached == transient::reserved(&exe),
        "请通过 Windows 设置打开卸载向导。"
    );
    let removing = detached
        || exe
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(SETUP_NAME));
    ensure!(
        args.is_empty() || detached || (updating.is_some() && !removing),
        "向导不接受这些参数。"
    );
    let _apartment = Apartment::enter()?;
    let locations = Locations::user()?;
    let package = if detached {
        let (guard, image) = Cleanup::receive(&locations.temp, &exe)?;
        *cleanup = Some(guard);
        Package::uninstaller(image)?
    } else if removing {
        Package::load_uninstaller(&exe)?
    } else {
        Package::load(&exe)?
    };
    let profile = if removing {
        Profile::default()
    } else {
        tt_lifecycle::inspect_profile()
            .context("无法检查用户数据。请备份并检查文件状态。若正迁移，请保留旧程序和两版数据，退出两版，使用同一目录和导入选项重试。中途不要再启动旧版或手动改计划。")?
    };
    let state = Snapshot::read(Registry::user(), locations, &exe, profile)?;
    if removing {
        state.validate_uninstall(&package)?;
        if !detached {
            ensure!(
                same(&exe, &state.root().join(SETUP_NAME)),
                "请从已安装的应用中打开卸载向导。"
            );
            return transient::detach(&state.locations.temp, &package);
        }
    }
    let _instance = Instance::single()?;
    if let Some(update) = updating {
        let old = state.installed.as_ref().context("缺少安装记录。")?;
        ensure!(
            state.profile.present
                && !state.profile.previous_version
                && old.manifest.app == update.original_hash()
                && same(update.exe(), &state.root().join(package::APP_NAME)),
            "升级目标或用户配置发生变化，已停止自动更新。"
        );
        let mut options = state.defaults();
        options.import = false;
        options.launch = update.restart();
        let request = Request {
            root: state.root(),
            action: Operation::Install(options),
            automatic: true,
        };
        apply_checked(&state, &package, &request, &mut |_, _| {}, Some(update))?;
        if options.launch {
            state.launch(Registry::user(), &request.root, &package)?;
        }
        return Ok(());
    }
    crate::ui::run(Arc::new(state), Arc::new(package), removing)
}
