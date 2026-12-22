//! `kassiber node`: the desktop's node actions for a terminal. A command ends
//! long before the node does, so a start always runs in the background.
use super::*;

/// Free space (GB) a new archive and a new space-saving node need.
const ARCHIVE_GB: u64 = 1000;
const PRUNED_GB: u64 = 50;
/// Core flushes its caches on shutdown; the supervisor kills it after 30 s.
const STOP_WAIT: Duration = Duration::from_secs(45);

type Reply = std::result::Result<Value, AppError>;

fn flag(value: &Value, key: &str) -> bool {
    get(value, key) == Some(&Value::Bool(true))
}
fn string<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    match get(value, key) {
        Some(Value::Str(text)) => text.as_str(),
        _ => None,
    }
}
fn conflict(message: &str, hint: &str) -> AppError {
    AppError::new("conflict", message).with_hint(hint)
}
fn validation(message: &str, hint: &str) -> AppError {
    AppError::new("validation", message).with_hint(hint)
}

pub fn execute(command: &str, args: &Value) -> Reply {
    let mut supervisor = Supervisor::default();
    match command {
        "node.status" => status(&mut supervisor),
        "node.start" => start(&mut supervisor, args),
        "node.stop" => stop(&mut supervisor),
        "node.sign-in" => {
            let enable = string(args, "enabled") == Some("on");
            if enable && login::elsewhere(&managed_root()?) {
                return Err(conflict(
                    "Another Kassiber program already starts the node at sign-in",
                    "Change it where it was turned on: in the app under Settings -> Bitcoin, or with that installation's kassiber command.",
                ));
            }
            supervisor
                .execute(
                    "ui.node.login",
                    Some(&dict([("enabled", Value::Bool(enable))])),
                )
                .map_err(|error| {
                    error.with_hint("Sign-in needs a node that has started once with Kassiber's private Tor (kassiber node start --download).")
                })?;
            status(&mut supervisor)
        }
        _ => Err(AppError::new("not_implemented", "Unknown node command")),
    }
}

/// The desktop runs a node of its own unless it was told to keep it running.
/// Only that process can report or stop it.
fn in_app(supervisor: &mut Supervisor) -> std::result::Result<bool, AppError> {
    let root = managed_root()?;
    let status = supervisor.execute("ui.node.status", None)?;
    if flag(&status, "background") {
        return Ok(false);
    }
    let Ok(lock) = fs::File::options()
        .write(true)
        .open(root.join(".supervisor"))
    else {
        return Ok(false);
    };
    Ok(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)))
}

fn status(supervisor: &mut Supervisor) -> Reply {
    let in_app = in_app(supervisor)?;
    let mut status = supervisor.execute("ui.node.status", None)?;
    if let Value::Dict(fields) = &mut status {
        if in_app {
            // This process cannot see the app's progress.
            for (key, value) in fields.iter_mut() {
                if *key == "stage".into() {
                    *value = s("running_in_app");
                }
            }
        }
        fields.push(("in_app".into(), Value::Bool(in_app)));
        fields.push((
            "autostart_elsewhere".into(),
            Value::Bool(login::elsewhere(&managed_root()?)),
        ));
    }
    Ok(status)
}

fn refuse_running(supervisor: &mut Supervisor) -> std::result::Result<(), AppError> {
    if in_app(supervisor)? {
        return Err(conflict(
            "The node is running inside the Kassiber app",
            "Use Settings -> Bitcoin in the app, or quit the app first.",
        ));
    }
    Ok(())
}

fn start(supervisor: &mut Supervisor, args: &Value) -> Reply {
    refuse_running(supervisor)?;
    let mut status = supervisor.execute("ui.node.status", None)?;
    if flag(&status, "background") {
        return Err(conflict(
            "The node is already running",
            "Run kassiber node status to see its progress.",
        ));
    }
    let configured = flag(&status, "configured");
    if let Some(folder) = string(args, "folder") {
        if configured {
            return Err(validation(
                "The node already has its folder",
                "Start it without --folder.",
            ));
        }
        let folder = kassiber_paths::canonicalize(Path::new(folder)).map_err(|_| {
            validation(
                "The folder does not exist",
                "Create it, or connect its drive, first.",
            )
        })?;
        let folder = folder
            .to_str()
            .ok_or_else(|| validation("The folder name is not valid text", "Rename it."))?;
        status = supervisor
            .execute("ui.node.location", Some(&dict([("folder", s(folder))])))
            .map_err(|error| match error.code.as_str() {
                "validation" => validation(
                    "The node cannot use this folder",
                    "Choose a writable local folder without a \"Kassiber Bitcoin Core\" subfolder, or one that holds a Bitcoin Core node.",
                ),
                _ => error,
            })?;
    }
    let asked = match (flag(args, "archive"), flag(args, "pruned")) {
        (true, _) => Some(false),
        (_, true) => Some(true),
        _ => None,
    };
    let known = match get(&status, "pruned") {
        Some(Value::Bool(pruned)) => Some(*pruned),
        _ => None,
    };
    let pruned = match (known, asked) {
        (Some(known), Some(asked)) if known != asked => {
            return Err(validation(
                if known {
                    "This node deletes old blocks and cannot become an archive"
                } else {
                    "This node keeps every block and is never pruned"
                },
                "Start it without --archive or --pruned.",
            ))
        }
        (Some(known), _) => known,
        (None, Some(asked)) => asked,
        (None, None) => {
            return Err(validation(
                "Choose how many blocks a new node keeps",
                "Pass --archive (at least 1 TB) or --pruned (at least 50 GB). This cannot be changed later.",
            ))
        }
    };
    if known.is_none() && !flag(args, "allow_low_space") {
        let needed = if pruned { PRUNED_GB } else { ARCHIVE_GB };
        let free = match get(&status, "available_gb") {
            Some(Value::Int(free)) => u64::try_from(free.clone()).ok(),
            _ => None,
        };
        if free.is_some_and(|free| free < needed) {
            return Err(validation(
                &format!(
                    "The drive has {} GB free; this node needs at least {needed} GB",
                    free.unwrap_or_default()
                ),
                "Choose a larger drive with --folder, use --pruned, or accept the risk with --allow-low-space.",
            ));
        }
    }
    let download = flag(args, "download");
    let tor = string(args, "tor").unwrap_or("private");
    let needs_core = !flag(&status, "installed");
    let needs_tor = tor == "private" && !flag(&status, "tor_installed");
    if (needs_core || needs_tor) && !download {
        return Err(AppError::new(
            "interaction_required",
            match (needs_core, needs_tor) {
                (true, true) => "Bitcoin Core and Tor are not installed yet",
                (true, false) => "Bitcoin Core is not installed yet",
                _ => "Tor is not installed yet",
            },
        )
        .with_hint("Pass --download to fetch and verify the pinned release. Tor comes from archive.torproject.org, which sees your IP address; Bitcoin Core comes from bitcoincore.org, through Tor unless --tor off."));
    }
    let mut start = vec![
        ("confirm", Value::Bool(true)),
        ("pruned", Value::Bool(pruned)),
        ("download", Value::Bool(needs_core)),
        ("background", Value::Bool(true)),
        ("tor_only", Value::Bool(tor != "off")),
    ];
    if tor == "private" {
        start.push(("tor_setup", s(if needs_tor { "install" } else { "start" })));
    }
    if let Some(id) = string(&status, "location_id") {
        start.push(("location_id", s(id)));
    }
    supervisor
        .execute("ui.node.start", Some(&dict(start)))
        .map_err(|error| {
            if error.code == "validation" {
                conflict(
                    "The node cannot start with its current settings",
                    "Check kassiber node status: the platform may be unsupported or the data drive missing.",
                )
            } else {
                error
            }
        })?;
    self::status(supervisor)
}

fn stop(supervisor: &mut Supervisor) -> Reply {
    refuse_running(supervisor)?;
    supervisor.execute("ui.node.stop", None)?;
    let until = Instant::now() + STOP_WAIT;
    loop {
        let status = status(supervisor)?;
        if !flag(&status, "background") {
            return Ok(status);
        }
        if Instant::now() >= until {
            return Err(AppError::new(
                "node_still_stopping",
                "Bitcoin Core is still shutting down",
            )
            .with_hint("Run kassiber node status again before you eject its drive.")
            .retryable(true));
        }
        thread::sleep(Duration::from_millis(200));
    }
}
