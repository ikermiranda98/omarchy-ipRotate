use std::fs;

use crate::bypass::{chrome_desired_state, chrome_pids_outside_slice};
use crate::config::{is_executable, Ctx};
use crate::history::{
    apps_excluded_list, chrome_state_saved, last_rotate, plugin_state_list, rotation_history_json,
};
use crate::policy::{
    nft_chrome_table_state, nft_table_state, nft_content, policy_present, systemctl_is_active,
    systemctl_is_enabled,
};
use crate::sysfiles::{unit_up};
use crate::util::{run_capture_secs, same_text_file, Res};
use crate::warp::{detect_iface, fetch_trace, trace_field, warp_state};

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

fn jbool(v: bool) -> &'static str {
    if v {
        "true"
    } else {
        "false"
    }
}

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

fn service_active() -> bool {
    run_capture_secs(
        "systemctl",
        &[
            "is-active".to_string(),
            "--quiet".to_string(),
            "warp-svc".to_string(),
        ],
        10,
        &[],
    )
    .map(|r| r.success)
    .unwrap_or(false)
}

pub fn status_mode(ctx: &mut Ctx) -> Res<()> {
    detect_iface(ctx)?;
    let svc_active = service_active();
    let raw_st = warp_state(ctx)?;
    let st = match raw_st.as_str() {
        "connected" => "conectado",
        "disconnected" => "desconectado",
        _ => "desconocido",
    };
    let (eg4, eg6) = if ctx.cfg.fast {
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
    let wd_active = unit_up(ctx, &ctx.cfg.watchdog_unit)?;
    if policy_present(ctx)? && !same_text_file(&ctx.cfg.nft_file, &nft_content(ctx)) {
        blq.push_str(", regla desactualizada");
    }
    let cst = nft_chrome_table_state(ctx)?;
    let ctab = match cst {
        0 => "activo".to_string(),
        1 => "ausente".to_string(),
        _ => "desconocido (sin sudo)".to_string(),
    };
    let cunit_enabled = systemctl_is_enabled(&ctx.cfg.chrome_bypass_unit)?;
    let cunit_active = systemctl_is_active(&ctx.cfg.chrome_bypass_unit)?;
    let mut cunit = if cunit_enabled {
        "habilitado".to_string()
    } else {
        "deshabilitado".to_string()
    };
    cunit.push_str(if cunit_active { "/activo" } else { "/inactivo" });
    let cwatch_active = systemctl_is_active(&ctx.cfg.chrome_watch_unit)?;
    let cwatch = if cwatch_active { "activo" } else { "parado" };
    let cwrap_installed = is_executable(&ctx.cfg.chrome_wrapper);
    let cwrap = if cwrap_installed { "instalado" } else { "ausente" };
    let ch_out = chrome_pids_outside_slice(ctx).len();
    let chrome_excluded = chrome_desired_state(ctx) == "on";
    let local_apps = apps_excluded_list(ctx);
    let apps_count = local_apps.len();
    let local_plugins = plugin_state_list(ctx);
    let plugins_count = local_plugins.len();
    let any_excluded = chrome_excluded || apps_count > 0 || plugins_count > 0;
    let history_val = rotation_history_json(ctx);
    let history_json = serde_json::to_string(&history_val).unwrap_or_else(|_| "[]".to_string());
    let mtu_path = format!("/sys/class/net/{}/mtu", ctx.cfg.warp_if);
    let mtu_raw = fs::read_to_string(&mtu_path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let mtu_ok = !mtu_raw.is_empty() && mtu_raw.chars().all(|c| c.is_ascii_digit());
    let mtu_json = if mtu_ok {
        mtu_raw.clone()
    } else {
        "null".to_string()
    };
    let last_ok_line = history_last_line(ctx, "] ok ");
    let last_fail_line = history_last_line(ctx, "] fail");
    let last_epoch = last_rotate(ctx);

    if ctx.cfg.json_out {
        let block_active_json = if bst == 0 {
            "true"
        } else if bst == 1 {
            "false"
        } else if eg4.is_empty() && !eg6.is_empty() {
            "true"
        } else {
            "null"
        };
        let bypass_active_json = if cst == 0 {
            "true"
        } else if cst == 1 {
            "false"
        } else {
            "null"
        };
        let apps_json = local_apps
            .iter()
            .map(|a| format!("\"{}\"", json_escape(a)))
            .collect::<Vec<_>>()
            .join(",");
        let plugins_json = local_plugins
            .iter()
            .map(|p| format!("\"{}\"", json_escape(p)))
            .collect::<Vec<_>>()
            .join(",");
        println!(
            "{{\"service_active\":{},\"warp_state\":\"{}\",\"warp_connected\":{},\"v4_block\":\"{}\",\"v4_block_active\":{},\"watchdog_active\":{},\"v6_down\":{},\"egress_v4\":\"{}\",\"egress_v6\":\"{}\",\"chrome_excluded\":{},\"apps_excluded\":[{}],\"plugins_excluded\":[{}],\"excluded_count\":{},\"any_excluded\":{},\"bypass_table\":\"{}\",\"bypass_table_active\":{},\"bypass_enabled\":{},\"bypass_active\":{},\"bypass_watch_active\":{},\"chrome_wrapper_installed\":{},\"chrome_pids_outside\":{},\"mtu\":{},\"last_rotate\":{},\"last_ok\":\"{}\",\"last_fail\":\"{}\",\"history\":{},\"fast\":{}}}",
            jbool(svc_active),
            json_escape(&raw_st),
            jbool(raw_st == "connected"),
            json_escape(&blq),
            block_active_json,
            jbool(wd_active),
            jbool(ctx.cfg.down_flag.exists()),
            json_escape(&eg4),
            json_escape(&eg6),
            jbool(chrome_excluded),
            apps_json,
            plugins_json,
            apps_count + (if chrome_excluded { 1 } else { 0 }) + plugins_count,
            jbool(any_excluded),
            json_escape(&ctab),
            bypass_active_json,
            jbool(cunit_enabled),
            jbool(cunit_active),
            jbool(cwatch_active),
            jbool(cwrap_installed),
            ch_out,
            mtu_json,
            last_epoch,
            json_escape(&last_ok_line),
            json_escape(&last_fail_line),
            history_json,
            jbool(ctx.cfg.fast)
        );
        return Ok(());
    }

    let svc = if svc_active { "activo" } else { "parado" };
    let wd = if wd_active { "activo" } else { "parado" };
    ctx.cfg.say(&format!("servicio:     {}", svc));
    ctx.cfg.say(&format!("estado:       {}", st));
    ctx.cfg.say(&format!("bloqueo v4:   {}", blq));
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
        ctab,
        cunit,
        cwatch,
        cwrap,
        ch_out
    ));
    let apps_str = if local_apps.is_empty() {
        "ninguna".to_string()
    } else {
        local_apps.join(" ")
    };
    ctx.cfg.say(&format!(
        "apps:         excluidas={}, total={}",
        apps_str,
        apps_count + (if chrome_excluded { 1 } else { 0 }) + plugins_count
    ));
    let plugins_str = if local_plugins.is_empty() {
        "ninguno".to_string()
    } else {
        local_plugins.join(" ")
    };
    ctx.cfg.say(&format!("plugins:      excluidos={}", plugins_str));
    let mtu_text = fs::read_to_string(&mtu_path)
        .map(|s| s.trim_end_matches('\n').trim_end_matches('\r').to_string())
        .unwrap_or_else(|_| "?".to_string());
    ctx.cfg.say(&format!("mtu:          {}", if mtu_text.is_empty() { "?" } else { &mtu_text }));
    ctx.cfg
        .say(&format!("egress v6:    {}", if eg6.is_empty() { "ninguno" } else { &eg6 }));
    ctx.cfg
        .say(&format!("egress v4:    {}", if eg4.is_empty() { "ninguno" } else { &eg4 }));
    ctx.cfg.say(&format!("última ok:    {}", last_ok_line));
    ctx.cfg.say(&format!("último fallo: {}", last_fail_line));
    Ok(())
}
