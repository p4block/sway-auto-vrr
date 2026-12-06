use serde_json::Value;
use std::env;
use std::error::Error;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

const DEFAULT_OUTPUT: &str = "eDP-1";
const COMMAND: u32 = 0;
const SUBSCRIBE: u32 = 2;
const GET_TREE: u32 = 4;
const SHUTDOWN: u32 = 0x8000_0006;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn receive(socket: &mut UnixStream) -> Result<(u32, String)> {
    let mut header = [0; 14];
    socket.read_exact(&mut header)?;
    if &header[..6] != b"i3-ipc" {
        return Err("invalid Sway IPC header".into());
    }

    let length = u32::from_ne_bytes(header[6..10].try_into()?);
    let kind = u32::from_ne_bytes(header[10..].try_into()?);
    if length > 64 * 1024 * 1024 {
        return Err("Sway IPC payload is too large".into());
    }
    let mut payload = vec![0; length as usize];
    socket.read_exact(&mut payload)?;
    Ok((kind, String::from_utf8(payload)?))
}

fn request(socket: &mut UnixStream, kind: u32, payload: &str) -> Result<Value> {
    let mut header = *b"i3-ipc\0\0\0\0\0\0\0\0";
    header[6..10].copy_from_slice(&u32::try_from(payload.len())?.to_ne_bytes());
    header[10..].copy_from_slice(&kind.to_ne_bytes());
    socket.write_all(&header)?;
    socket.write_all(payload.as_bytes())?;
    let (reply_kind, reply) = receive(socket)?;
    if reply_kind != kind {
        return Err(format!("expected Sway IPC reply {kind}, got {reply_kind}").into());
    }
    Ok(serde_json::from_str(&reply)?)
}

fn children(node: &Value) -> impl Iterator<Item = &Value> {
    ["nodes", "floating_nodes"]
        .into_iter()
        .filter_map(|key| node[key].as_array())
        .flatten()
}

fn has_fullscreen(node: &Value, mode: u64) -> bool {
    // Sway reports fullscreen_mode = 1 on workspace nodes even when they are empty.
    let is_container = matches!(node["type"].as_str(), Some("con" | "floating_con"));
    (is_container && node["fullscreen_mode"].as_u64() == Some(mode))
        || children(node).any(|child| has_fullscreen(child, mode))
}

fn panel_state(tree: &Value, output: &str) -> Option<(bool, bool)> {
    let panel = children(tree).find(|node| node["type"] == "output" && node["name"] == output)?;
    if panel["power"] == false {
        return None;
    }

    let visible_workspace = panel["current_workspace"].as_str()?;
    let fullscreen = children(panel).any(|node| {
        node["type"] == "workspace" && node["name"] == visible_workspace && has_fullscreen(node, 1)
    }) || has_fullscreen(tree, 2);
    let enabled = panel["adaptive_sync_status"] == "enabled";
    Some((fullscreen, enabled))
}

fn next_setting(
    tree: &Value,
    output: &str,
    pending: &mut Option<bool>,
    reloaded: bool,
) -> Option<&'static str> {
    let Some((wanted, enabled)) = panel_state(tree, output) else {
        *pending = None;
        return None;
    };

    // Sway can acknowledge an output command before applying it.
    if reloaded || (*pending != Some(wanted) && (enabled != wanted || pending.is_some())) {
        *pending = Some(wanted);
        return Some(if wanted { "on" } else { "off" });
    }
    if enabled == wanted {
        *pending = None;
    }
    None
}

fn monitor(
    mut commands: UnixStream,
    mut events: UnixStream,
    output: &str,
    log_actions: bool,
) -> Result<()> {
    let timeout = Some(Duration::from_secs(5));
    for socket in [&commands, &events] {
        socket.set_read_timeout(timeout)?;
        socket.set_write_timeout(timeout)?;
    }
    let reply = request(
        &mut events,
        SUBSCRIBE,
        r#"["window","workspace","output","shutdown"]"#,
    )?;
    if reply["success"] != true {
        return Err(format!("Sway rejected the event subscription: {reply}").into());
    }
    events.set_read_timeout(None)?;
    if log_actions {
        eprintln!("sway-auto-vrr: monitoring fullscreen on {output}");
    }

    let mut pending = None;
    let mut reloaded = false;
    loop {
        let tree = request(&mut commands, GET_TREE, "")?;
        if let Some(state) = next_setting(&tree, output, &mut pending, reloaded) {
            let reply = request(
                &mut commands,
                COMMAND,
                &format!("output {output} adaptive_sync {state}"),
            )?;
            if reply[0]["success"] != true {
                return Err(format!("Sway rejected adaptive_sync {state}: {reply}").into());
            }
            if log_actions {
                eprintln!("sway-auto-vrr: Sway accepted adaptive_sync {state} for {output}");
            }
        }
        reloaded = false;

        loop {
            let (kind, event) = receive(&mut events)?;
            if kind == SHUTDOWN {
                return Ok(());
            }
            let event: Value = serde_json::from_str(&event)?;
            match event["change"].as_str() {
                Some("title" | "urgent" | "mark") => continue,
                Some("reload") => reloaded = true,
                _ => {}
            }
            break;
        }
    }
}

fn run() -> Result<()> {
    let path = env::var_os("SWAYSOCK").ok_or("SWAYSOCK is not set")?;
    let path = Path::new(&path);
    let output = env::var_os("SWAY_AUTO_VRR_OUTPUT").unwrap_or_else(|| DEFAULT_OUTPUT.into());
    let output = output
        .to_str()
        .filter(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
        })
        .ok_or("SWAY_AUTO_VRR_OUTPUT must be a connector name such as eDP-1")?;
    let log_actions = env::var_os("SWAY_AUTO_VRR_LOG").is_some_and(|value| value == "1");
    monitor(
        UnixStream::connect(path)?,
        UnixStream::connect(path)?,
        output,
        log_actions,
    )
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("sway-auto-vrr: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn follows_visible_fullscreen_and_cancels_a_pending_enable() {
        let mut tree = json!({
            "type": "root",
            "nodes": [
                {
                    "type": "output", "name": DEFAULT_OUTPUT,
                    "current_workspace": "1", "adaptive_sync_status": "disabled",
                    "nodes": [
                        {"type": "workspace", "name": "1", "fullscreen_mode": 1,
                         "nodes": [{"type": "con", "fullscreen_mode": 0}]},
                        {"type": "workspace", "name": "2", "fullscreen_mode": 1,
                         "floating_nodes": [{"type": "floating_con", "fullscreen_mode": 1}]}
                    ]
                },
                {"type": "output", "name": "DP-1",
                 "current_workspace": "3", "adaptive_sync_status": "disabled",
                 "nodes": [{"type": "workspace", "name": "3", "fullscreen_mode": 1,
                            "nodes": [{"type": "con", "fullscreen_mode": 1}]}]}
            ]
        });
        let mut pending = None;
        assert_eq!(panel_state(&tree, "DP-1"), Some((true, false)));
        for (workspace, status, expected) in [
            ("1", "disabled", None),
            ("2", "disabled", Some("on")),
            ("2", "disabled", None),
            ("1", "disabled", Some("off")),
            ("1", "disabled", None),
            ("2", "disabled", Some("on")),
            ("2", "enabled", None),
            ("1", "enabled", Some("off")),
        ] {
            let panel = &mut tree["nodes"][0];
            panel["current_workspace"] = json!(workspace);
            panel["adaptive_sync_status"] = json!(status);
            assert_eq!(
                next_setting(&tree, DEFAULT_OUTPUT, &mut pending, false),
                expected
            );
        }

        let panel = &mut tree["nodes"][0];
        panel["current_workspace"] = json!("2");
        panel["nodes"][1]["floating_nodes"][0]["fullscreen_mode"] = json!(0);
        pending = None;
        assert_eq!(
            next_setting(&tree, DEFAULT_OUTPUT, &mut pending, false),
            Some("off")
        );

        tree["nodes"][1]["nodes"][0]["nodes"][0]["fullscreen_mode"] = json!(2);
        assert_eq!(
            next_setting(&tree, DEFAULT_OUTPUT, &mut pending, false),
            Some("on")
        );
        assert_eq!(
            next_setting(&tree, DEFAULT_OUTPUT, &mut pending, true),
            Some("on")
        );

        tree["nodes"][0]["power"] = json!(false);
        assert_eq!(
            next_setting(&tree, DEFAULT_OUTPUT, &mut pending, false),
            None
        );
        tree["nodes"][0]["power"] = json!(true);
        tree["nodes"][0]["adaptive_sync_status"] = json!("disabled");
        assert_eq!(
            next_setting(&tree, DEFAULT_OUTPUT, &mut pending, false),
            Some("on")
        );
    }
}
