//! PATH commands — fifth index source (port of `src-tauri/src/commands.rs`).

use std::collections::HashMap;
use std::path::PathBuf;

use crate::indexer::index_name_key;
use crate::AppInfo;

pub struct CommandDef {
    pub name: &'static str,
    pub cmd: &'static str,
    pub aliases: &'static [&'static str],
}

pub const COMMANDS: &[CommandDef] = &[
    CommandDef { name: "计算器", cmd: "calc", aliases: &["calculator", "calc"] },
    CommandDef { name: "记事本", cmd: "notepad", aliases: &["notepad"] },
    CommandDef { name: "画图", cmd: "mspaint", aliases: &["paint", "mspaint"] },
    CommandDef { name: "截图工具", cmd: "snippingtool", aliases: &["snippingtool", "screenshot"] },
    CommandDef { name: "Windows 终端", cmd: "wt", aliases: &["terminal", "wt"] },
    CommandDef { name: "任务管理器", cmd: "taskmgr", aliases: &["taskmgr", "task manager"] },
    CommandDef { name: "命令提示符", cmd: "cmd", aliases: &["cmd", "command prompt"] },
    CommandDef { name: "Windows PowerShell", cmd: "powershell", aliases: &["powershell", "pwsh"] },
    CommandDef { name: "注册表编辑器", cmd: "regedit", aliases: &["regedit", "registry"] },
    CommandDef { name: "文件资源管理器", cmd: "explorer", aliases: &["explorer"] },
    CommandDef { name: "控制面板", cmd: "control", aliases: &["control", "control panel"] },
    CommandDef { name: "设备管理器", cmd: "devmgmt.msc", aliases: &["devmgmt", "device manager"] },
    CommandDef { name: "磁盘管理", cmd: "diskmgmt.msc", aliases: &["diskmgmt", "disk management"] },
    CommandDef { name: "服务", cmd: "services.msc", aliases: &["services"] },
    CommandDef { name: "事件查看器", cmd: "eventvwr.msc", aliases: &["eventvwr"] },
    CommandDef { name: "计算机管理", cmd: "compmgmt.msc", aliases: &["compmgmt"] },
    CommandDef { name: "任务计划程序", cmd: "taskschd.msc", aliases: &["taskschd"] },
    CommandDef { name: "高级安全 Windows 防火墙", cmd: "wf.msc", aliases: &["wf.msc", "firewall"] },
    CommandDef { name: "证书管理器", cmd: "certmgr.msc", aliases: &["certmgr"] },
    CommandDef { name: "系统配置", cmd: "msconfig", aliases: &["msconfig"] },
    CommandDef { name: "系统信息", cmd: "msinfo32", aliases: &["msinfo32"] },
    CommandDef { name: "资源监视器", cmd: "resmon", aliases: &["resmon"] },
    CommandDef { name: "性能监视器", cmd: "perfmon", aliases: &["perfmon"] },
    CommandDef { name: "磁盘清理", cmd: "cleanmgr", aliases: &["cleanmgr"] },
    CommandDef { name: "磁盘碎片整理", cmd: "dfrgui", aliases: &["defrag", "dfrgui"] },
    CommandDef { name: "远程桌面连接", cmd: "mstsc", aliases: &["mstsc", "rdp"] },
    CommandDef { name: "DirectX 诊断工具", cmd: "dxdiag", aliases: &["dxdiag"] },
    CommandDef { name: "音量合成器", cmd: "sndvol", aliases: &["sndvol", "volume"] },
    CommandDef { name: "字符映射表", cmd: "charmap", aliases: &["charmap"] },
    CommandDef { name: "屏幕键盘", cmd: "osk", aliases: &["osk"] },
    CommandDef { name: "放大镜", cmd: "magnify", aliases: &["magnify"] },
    CommandDef { name: "步骤记录器", cmd: "psr", aliases: &["psr"] },
    CommandDef { name: "Windows 版本信息", cmd: "winver", aliases: &["winver", "about windows"] },
    CommandDef { name: "程序和功能", cmd: "appwiz.cpl", aliases: &["appwiz", "uninstall"] },
    CommandDef { name: "系统属性", cmd: "sysdm.cpl", aliases: &["sysdm"] },
    CommandDef { name: "网络连接", cmd: "ncpa.cpl", aliases: &["ncpa"] },
    CommandDef { name: "电源选项", cmd: "powercfg.cpl", aliases: &["powercfg"] },
];

const COMMENT: &str = "系统命令";

const MERGE_ALIASES: &[(&str, &[&str])] =
    &[("Windows 终端", &["终端", "Windows Terminal", "Terminal"])];

pub fn apply_commands(apps: &mut Vec<AppInfo>) {
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (i, a) in apps.iter().enumerate() {
        by_name.entry(index_name_key(&a.name)).or_insert(i);
    }

    for def in COMMANDS {
        let key = index_name_key(def.name);
        let target = by_name.get(&key).copied().or_else(|| {
            MERGE_ALIASES
                .iter()
                .find(|(from, _)| index_name_key(from) == key)
                .and_then(|(_, candidates)| {
                    candidates
                        .iter()
                        .find_map(|n| by_name.get(&index_name_key(n)).copied())
                })
        });

        if let Some(i) = target {
            let existing = &mut apps[i];
            let mut extra: Vec<String> = Vec::new();
            if index_name_key(&existing.name) != key {
                extra.push(def.name.to_string());
            }
            extra.extend(def.aliases.iter().map(|s| s.to_string()));
            for s in extra {
                let dup = existing.aliases.iter().any(|a| a.eq_ignore_ascii_case(&s));
                if !dup {
                    existing.aliases.push(s);
                }
            }
            continue;
        }

        let Some(full) = resolve_on_path(def.cmd) else { continue };
        let full = full.to_string_lossy().to_string();
        apps.push(AppInfo {
            name: def.name.to_string(),
            comment: Some(COMMENT.to_string()),
            launch_path: full.clone(),
            target_path: full,
            icon: None,
            aliases: def.aliases.iter().map(|s| (*s).to_string()).collect(),
        });
        by_name.insert(key, apps.len() - 1);
    }
}

pub fn resolve_on_path(cmd: &str) -> Option<PathBuf> {
    if cmd.contains('\\') || cmd.contains('/') {
        let p = PathBuf::from(cmd);
        return if p.is_file() { Some(p) } else { None };
    }

    let has_ext = std::path::Path::new(cmd).extension().is_some();
    let exts = if has_ext { Vec::new() } else { pathext_list() };

    for dir in path_dirs() {
        if has_ext {
            let candidate = dir.join(cmd);
            if candidate.is_file() {
                return Some(candidate);
            }
        } else {
            for ext in &exts {
                let candidate = dir.join(format!("{cmd}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn path_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let aliases = PathBuf::from(local).join("Microsoft").join("WindowsApps");
        if aliases.is_dir() {
            dirs.push(aliases);
        }
    }
    dirs
}

fn pathext_list() -> Vec<String> {
    let raw = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
    raw.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_no_duplicate_names() {
        let mut seen = std::collections::HashSet::new();
        for def in COMMANDS {
            assert!(seen.insert(index_name_key(def.name)), "duplicate: {}", def.name);
        }
    }

    #[test]
    fn existing_entry_gets_aliases_instead_of_a_new_row() {
        let mut apps = vec![AppInfo {
            name: "计算器".to_string(),
            comment: Some("商店应用".to_string()),
            launch_path: "store:Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_string(),
            target_path: "store:Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_string(),
            icon: None,
            aliases: Vec::new(),
        }];
        apply_commands(&mut apps);
        let rows: Vec<_> = apps.iter().filter(|a| a.name == "计算器").collect();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].aliases.iter().any(|a| a == "calc"));
        assert!(rows[0].aliases.iter().any(|a| a == "calculator"));
        assert!(rows[0].launch_path.starts_with("store:"));
    }

    #[test]
    fn terminal_merges_into_the_store_row() {
        for store_name in ["终端", "Terminal", "Windows Terminal"] {
            let aumid = "store:Microsoft.WindowsTerminal_8wekyb3d8bbwe!App";
            let mut apps = vec![AppInfo {
                name: store_name.to_string(),
                comment: Some("商店应用".to_string()),
                launch_path: aumid.to_string(),
                target_path: aumid.to_string(),
                icon: None,
                aliases: Vec::new(),
            }];
            apply_commands(&mut apps);
            let rows: Vec<_> = apps
                .iter()
                .filter(|a| {
                    let n = index_name_key(&a.name);
                    n.contains("terminal") || n.contains("终端")
                })
                .collect();
            assert_eq!(rows.len(), 1, "store_name={store_name}");
            assert!(rows[0].launch_path.starts_with("store:"));
            for want in ["wt", "terminal", "Windows 终端"] {
                assert!(rows[0].aliases.iter().any(|a| a == want), "missing {want}");
            }
        }
    }
}
