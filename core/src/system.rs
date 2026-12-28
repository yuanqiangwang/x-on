//! Built-in system features — exact port of `src-tauri/src/system.rs`.

pub struct SystemFeature {
    pub name: &'static str,
    pub uri: &'static str,
}

pub fn builtin_system_features() -> &'static [SystemFeature] {
    &[
        SystemFeature { name: "个性化", uri: "ms-settings:personalization" },
        SystemFeature { name: "显示", uri: "ms-settings:display" },
        SystemFeature { name: "声音", uri: "ms-settings:sound" },
        SystemFeature { name: "网络", uri: "ms-settings:network-status" },
        SystemFeature { name: "蓝牙", uri: "ms-settings:bluetooth" },
        SystemFeature { name: "存储", uri: "ms-settings:storagesense" },
        SystemFeature { name: "关于", uri: "ms-settings:about" },
        SystemFeature { name: "默认应用", uri: "ms-settings:defaultapps" },
        SystemFeature { name: "电源和睡眠", uri: "ms-settings:powersleep" },
        SystemFeature { name: "通知", uri: "ms-settings:notifications" },
        SystemFeature { name: "锁屏", uri: "ms-settings:lockscreen" },
        SystemFeature { name: "颜色", uri: "ms-settings:colors" },
        SystemFeature { name: "任务栏", uri: "ms-settings:taskbar" },
        SystemFeature { name: "主题", uri: "ms-settings:themes" },
        SystemFeature { name: "日期和时间", uri: "ms-settings:dateandtime" },
        SystemFeature { name: "打印机和扫描仪", uri: "ms-settings:printers" },
        SystemFeature { name: "Windows 更新", uri: "ms-settings:windowsupdate" },
        SystemFeature { name: "此电脑", uri: "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}" },
        SystemFeature { name: "回收站", uri: "::{645FF040-5081-101B-9F08-00AA002F954E}" },
    ]
}

/// Exact emoji mapping from `src/main.ts` (fallback `⚙️` for other system URIs).
pub fn system_emoji(path: &str) -> Option<&'static str> {
    let known = match path {
        "ms-settings:personalization" => "🎨",
        "ms-settings:display" => "🖥️",
        "ms-settings:sound" => "🔊",
        "ms-settings:network-status" => "🌐",
        "ms-settings:bluetooth" => "📡",
        "ms-settings:storagesense" => "💾",
        "ms-settings:about" => "ℹ️",
        "ms-settings:defaultapps" => "🧩",
        "ms-settings:powersleep" => "🔋",
        "ms-settings:notifications" => "🔔",
        "ms-settings:lockscreen" => "🔒",
        "ms-settings:colors" => "🌈",
        "ms-settings:taskbar" => "📊",
        "ms-settings:themes" => "🖼️",
        "ms-settings:dateandtime" => "🕒",
        "ms-settings:printers" => "🖨️",
        "ms-settings:windowsupdate" => "🔄",
        "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}" => "💻",
        "::{645FF040-5081-101B-9F08-00AA002F954E}" => "🗑️",
        _ => return if crate::is_system_uri(path) { Some("⚙️") } else { None },
    };
    Some(known)
}
