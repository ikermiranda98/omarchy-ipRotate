use std::fs;

use serde_json::{Map, Value};

use crate::bypass::{chrome_desired_state, chrome_pids_outside_slice};
use crate::config::{is_executable, Ctx};
use crate::history::{
    apps_excluded_list, chrome_state_saved, last_rotate, plugin_state_list, rotation_history_json,
};
use crate::policy::{
    nft_chrome_table_state, nft_table_state, nft_content, policy_present,
};
use crate::sysfiles::{systemctl_active_states, systemctl_enabled_states};
use crate::util::{same_text_file, Res};
use crate::warp::{detect_iface, fetch_trace, trace_field, warp_state};

fn history_last_line(ctx: &Ctx, needle: &str) -> String {
    match fs::read_to_string(&ctx.cfg.history) {
        Ok(text) => text
            .lines()
            .rev()
            .find(|l| l.contains(needle))
            .unwrap_or("")
            .to_string(),
        Err(_) => String::new(),
    }
}

struct StatusData {
    svc_active: bool,
    raw_st: String,
    eg4: String,
    eg6: String,
    bst: i32,
    blq: String,
    wd_active: bool,
    v6_down: bool,
    cst: i32,
    ctab: String,
    cunit_enabled: bool,
    cunit_active: bool,
    cwatch_active: bool,
    cwrap_installed: bool,
    ch_out: usize,
    chrome_excluded: bool,
    local_apps: Vec<String>,
    local_plugins: Vec<String>,
    any_excluded: bool,
    history: Value,
    mtu: Option<String>,
    mtu_text: String,
    last_ok_line: String,
    last_fail_line: String,
    last_epoch: i64,
}

fn collect_status(ctx: &mut Ctx, fast: bool) -> Res<StatusData> {
    detect_iface(ctx)?;

    // Query all status units in one is-active and one is-enabled call. The
    // individual helpers remain available for actions and cleanup paths.
    let active_units = vec![
        "warp-svc".to_string(),
        ctx.cfg.watchdog_unit.clone(),
        ctx.cfg.chrome_bypass_unit.clone(),
        ctx.cfg.chrome_watch_unit.clone(),
    ];
    let enabled_units = vec![
        ctx.cfg.watchdog_unit.clone(),
        ctx.cfg.chrome_bypass_unit.clone(),
    ];
    let active = systemctl_active_states(&active_units)?;
    let enabled = systemctl_enabled_states(&enabled_units)?;
    let svc_active = active.first().copied().unwrap_or(false);
    let wd_active = enabled.first().copied().unwrap_or(false)
        && active.get(1).copied().unwrap_or(false);
    let v6_down = ctx.cfg.down_flag.exists();
    let cunit_active = active.get(2).copied().unwrap_or(false);
    let cwatch_active = active.get(3).copied().unwrap_or(false);
    let cunit_enabled = enabled.get(1).copied().unwrap_or(false);

    let raw_st = warp_state(ctx)?;
    let (eg4, eg6) = if fast {
        (String::new(), String::new())
    } else {
        let out4 = fetch_trace(ctx, Some("4"))?;
        let out6 = fetch_trace(ctx, Some("6"))?;
        (trace_field(&out4, "ip"), trace_field(&out6, "ip"))
    };
    let bst = nft_table_state(ctx)?;
    let mut blq = match bst {
        0 => "activo".to_string(),
        1 => "ausente".to_string(),
        _ => {
            if eg4.is_empty() && !eg6.is_empty() {
                "activo (deducido: v4 no sale)".to_string()
            } else {
                "desconocido (sin sudo)".to_string()
            }
        }
    };
    if policy_present(ctx)? && !same_text_file(&ctx.cfg.nft_file, &nft_content(ctx)) {
        blq.push_str(", regla desactualizada");
    }
    let cst = nft_chrome_table_state(ctx)?;
    let ctab = match cst {
        0 => "activo".to_string(),
        1 => "ausente".to_string(),
        _ => "desconocido (sin sudo)".to_string(),
    };
    let cwrap_installed = is_executable(&ctx.cfg.chrome_wrapper);
    let ch_out = chrome_pids_outside_slice(ctx).len();
    let chrome_excluded = chrome_desired_state(ctx) == "on";
    let local_apps = apps_excluded_list(ctx);
    let local_plugins = plugin_state_list(ctx);
    let any_excluded =
        chrome_excluded || !local_apps.is_empty() || !local_plugins.is_empty();
    let history = rotation_history_json(ctx);
    let mtu_path = format!("/sys/class/net/{}/mtu", ctx.cfg.warp_if);
    let mtu_text = fs::read_to_string(&mtu_path)
        .map(|s| s.trim_end_matches('\n').trim_end_matches('\r').to_string())
        .unwrap_or_else(|_| "?".to_string());
    let mtu_raw = mtu_text.trim();
    let mtu_ok = !mtu_raw.is_empty() && mtu_raw.chars().all(|c| c.is_ascii_digit());
    let mtu = if mtu_ok {
        Some(mtu_raw.to_string())
    } else {
        None
    };
    let last_ok_line = history_last_line(ctx, "] ok ");
    let last_fail_line = history_last_line(ctx, "] fail");
    let last_epoch = last_rotate(ctx);

    Ok(StatusData {
        svc_active,
        raw_st,
        eg4,
        eg6,
        bst,
        blq,
        wd_active,
        v6_down,
        cst,
        ctab,
        cunit_enabled,
        cunit_active,
        cwatch_active,
        cwrap_installed,
        ch_out,
        chrome_excluded,
        local_apps,
        local_plugins,
        any_excluded,
        history,
        mtu,
        mtu_text,
        last_ok_line,
        last_fail_line,
        last_epoch,
    })
}

fn status_value(data: &StatusData, fast: bool) -> Value {
    let block_active = match data.bst {
        0 => Some(true),
        1 => Some(false),
        _ if data.eg4.is_empty() && !data.eg6.is_empty() => Some(true),
        _ => None,
    };
    let bypass_active = match data.cst {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    };
    let excluded_count = data.local_apps.len()
        + (if data.chrome_excluded { 1 } else { 0 })
        + data.local_plugins.len();

    let mut obj = Map::new();
    obj.insert("service_active".into(), Value::Bool(data.svc_active));
    obj.insert("warp_state".into(), Value::String(data.raw_st.clone()));
    obj.insert(
        "warp_connected".into(),
        Value::Bool(data.raw_st == "connected"),
    );
    obj.insert("v4_block".into(), Value::String(data.blq.clone()));
    obj.insert(
        "v4_block_active".into(),
        block_active.map(Value::Bool).unwrap_or(Value::Null),
    );
    obj.insert("watchdog_active".into(), Value::Bool(data.wd_active));
    obj.insert("v6_down".into(), Value::Bool(data.v6_down));
    obj.insert("egress_v4".into(), Value::String(data.eg4.clone()));
    obj.insert("egress_v6".into(), Value::String(data.eg6.clone()));
    obj.insert(
        "chrome_excluded".into(),
        Value::Bool(data.chrome_excluded),
    );
    obj.insert(
        "apps_excluded".into(),
        Value::Array(
            data.local_apps
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        ),
    );
    obj.insert(
        "plugins_excluded".into(),
        Value::Array(
            data.local_plugins
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        ),
    );
    obj.insert("excluded_count".into(), Value::from(excluded_count));
    obj.insert("any_excluded".into(), Value::Bool(data.any_excluded));
    obj.insert("bypass_table".into(), Value::String(data.ctab.clone()));
    obj.insert(
        "bypass_table_active".into(),
        bypass_active.map(Value::Bool).unwrap_or(Value::Null),
    );
    obj.insert(
        "bypass_enabled".into(),
        Value::Bool(data.cunit_enabled),
    );
    obj.insert(
        "bypass_active".into(),
        Value::Bool(data.cunit_active),
    );
    obj.insert(
        "bypass_watch_active".into(),
        Value::Bool(data.cwatch_active),
    );
    obj.insert(
        "chrome_wrapper_installed".into(),
        Value::Bool(data.cwrap_installed),
    );
    obj.insert("chrome_pids_outside".into(), Value::from(data.ch_out));
    obj.insert(
        "mtu".into(),
        data.mtu
            .as_deref()
            .and_then(|s| s.parse::<u64>().ok())
            .map(Value::from)
            .unwrap_or(Value::Null),
    );
    obj.insert("last_rotate".into(), Value::from(data.last_epoch));
    obj.insert(
        "last_ok".into(),
        Value::String(data.last_ok_line.clone()),
    );
    obj.insert(
        "last_fail".into(),
        Value::String(data.last_fail_line.clone()),
    );
    obj.insert("history".into(), data.history.clone());
    obj.insert("fast".into(), Value::Bool(fast));
    Value::Object(obj)
}

/// Collects the same status object returned by `--status-json` without
/// spawning another helper process. Used by the long-lived daemon.
pub fn status_json(ctx: &mut Ctx, fast: bool) -> Res<Value> {
    let data = collect_status(ctx, fast)?;
    Ok(status_value(&data, fast))
}

fn status_json_text(data: &StatusData, fast: bool) -> String {
    let json = |value: &Value| serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
    let block_active = match data.bst {
        0 => Some(true),
        1 => Some(false),
        _ if data.eg4.is_empty() && !data.eg6.is_empty() => Some(true),
        _ => None,
    };
    let bypass_active = match data.cst {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    };
    let excluded_count = data.local_apps.len()
        + (if data.chrome_excluded { 1 } else { 0 })
        + data.local_plugins.len();
    let block_active_json = block_active
        .map(|v| if v { "true" } else { "false" }.to_string())
        .unwrap_or_else(|| "null".to_string());
    let bypass_active_json = bypass_active
        .map(|v| if v { "true" } else { "false" }.to_string())
        .unwrap_or_else(|| "null".to_string());
    let mtu_json = data
        .mtu
        .as_deref()
        .and_then(|s| s.parse::<u64>().ok())
        .map(|v| v.to_string())
        .unwrap_or_else(|| "null".to_string());
    format!(
        "{{\"service_active\":{},\"warp_state\":{},\"warp_connected\":{},\"v4_block\":{},\"v4_block_active\":{},\"watchdog_active\":{},\"v6_down\":{},\"egress_v4\":{},\"egress_v6\":{},\"chrome_excluded\":{},\"apps_excluded\":{},\"plugins_excluded\":{},\"excluded_count\":{},\"any_excluded\":{},\"bypass_table\":{},\"bypass_table_active\":{},\"bypass_enabled\":{},\"bypass_active\":{},\"bypass_watch_active\":{},\"chrome_wrapper_installed\":{},\"chrome_pids_outside\":{},\"mtu\":{},\"last_rotate\":{},\"last_ok\":{},\"last_fail\":{},\"history\":{},\"fast\":{}}}",
        data.svc_active,
        json(&Value::String(data.raw_st.clone())),
        data.raw_st == "connected",
        json(&Value::String(data.blq.clone())),
        block_active_json,
        data.wd_active,
        data.v6_down,
        json(&Value::String(data.eg4.clone())),
        json(&Value::String(data.eg6.clone())),
        data.chrome_excluded,
        json(&Value::Array(
            data.local_apps
                .iter()
                .cloned()
                .map(Value::String)
                .collect()
        )),
        json(&Value::Array(
            data.local_plugins
                .iter()
                .cloned()
                .map(Value::String)
                .collect()
        )),
        excluded_count,
        data.any_excluded,
        json(&Value::String(data.ctab.clone())),
        bypass_active_json,
        data.cunit_enabled,
        data.cunit_active,
        data.cwatch_active,
        data.cwrap_installed,
        data.ch_out,
        mtu_json,
        data.last_epoch,
        json(&Value::String(data.last_ok_line.clone())),
        json(&Value::String(data.last_fail_line.clone())),
        json(&data.history),
        fast,
    )
}

pub fn status_mode(ctx: &mut Ctx) -> Res<()> {
    let fast = ctx.cfg.fast;
    let data = collect_status(ctx, fast)?;
    if ctx.cfg.json_out {
        println!("{}", status_json_text(&data, fast));
        return Ok(());
    }

    let svc = if data.svc_active { "activo" } else { "parado" };
    let st = match data.raw_st.as_str() {
        "connected" => "conectado",
        "disconnected" => "desconectado",
        _ => "desconocido",
    };
    let wd = if data.wd_active { "activo" } else { "parado" };
    ctx.cfg.say(&format!("servicio:     {}", svc));
    ctx.cfg.say(&format!("estado:       {}", st));
    ctx.cfg.say(&format!("bloqueo v4:   {}", data.blq));
    ctx.cfg.say(&format!("watchdog:     {}", wd));
    ctx.cfg.say(&format!(
        "v6 caído:     {}",
        if ctx.cfg.down_flag.exists() {
            "sí (bloqueo retirado)"
        } else {
            "no"
        }
    ));
    ctx.cfg.say(&format!(
        "chrome:       preferencia={}, tabla={}, unidad={}, vigilancia={}, lanzador={}, fuera de slice={}",
        chrome_state_saved(ctx),
        data.ctab,
        {
            let mut cunit = if data.cunit_enabled {
                "habilitado".to_string()
            } else {
                "deshabilitado".to_string()
            };
            cunit.push_str(if data.cunit_active {
                "/activo"
            } else {
                "/inactivo"
            });
            cunit
        },
        if data.cwatch_active { "activo" } else { "parado" },
        if data.cwrap_installed {
            "instalado"
        } else {
            "ausente"
        },
        data.ch_out
    ));
    let apps_str = if data.local_apps.is_empty() {
        "ninguna".to_string()
    } else {
        data.local_apps.join(" ")
    };
    let total = data.local_apps.len()
        + (if data.chrome_excluded { 1 } else { 0 })
        + data.local_plugins.len();
    ctx.cfg
        .say(&format!("apps:         excluidas={}, total={}", apps_str, total));
    let plugins_str = if data.local_plugins.is_empty() {
        "ninguno".to_string()
    } else {
        data.local_plugins.join(" ")
    };
    ctx.cfg
        .say(&format!("plugins:      excluidos={}", plugins_str));
    ctx.cfg.say(&format!(
        "mtu:          {}",
        if data.mtu_text.is_empty() {
            "?"
        } else {
            &data.mtu_text
        }
    ));
    ctx.cfg.say(&format!(
        "egress v6:    {}",
        if data.eg6.is_empty() {
            "ninguno"
        } else {
            &data.eg6
        }
    ));
    ctx.cfg.say(&format!(
        "egress v4:    {}",
        if data.eg4.is_empty() {
            "ninguno"
        } else {
            &data.eg4
        }
    ));
    ctx.cfg
        .say(&format!("última ok:    {}", data.last_ok_line));
    ctx.cfg
        .say(&format!("último fallo: {}", data.last_fail_line));
    Ok(())
}
