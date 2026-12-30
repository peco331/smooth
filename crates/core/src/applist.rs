//! All apps in Start: under letters, in the folders the Start menu of Windows has them in, and which letters there are.
use crate::search::fold;
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Letter(char),
    Folder {
        name: String,
        count: usize,
        open: bool,
    },
    /// The place in the list that was given, and whether it is shown inside a folder.
    App {
        at: usize,
        inside: bool,
    },
}

/// `#` in front for digits and signs, `…` at the end for writing without letters of its own, such as Chinese.
fn letter(name: &str) -> (u8, char) {
    match name.trim_start().chars().next().map(fold) {
        Some(c) if c.is_alphabetic() && (c as u32) < 0x2E80 => (1, c.to_uppercase().next().unwrap_or(c)),
        Some(c) if c.is_alphabetic() => (2, '…'),
        _ => (0, '#'),
    }
}
fn key(name: &str) -> String {
    name.trim_start().chars().map(fold).collect()
}

/// `apps` are names and folders. A folder with a single app would only be in the way of it.
pub fn rows(apps: &[(&str, &str)], open: &BTreeSet<String>) -> Vec<Row> {
    let mut folders: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, (_, f)) in apps.iter().enumerate().filter(|a| !a.1 .1.is_empty()) {
        folders.entry(key(f)).or_default().push(i);
    }
    folders.retain(|_, v| v.len() > 1);
    let alone = (0..apps.len()).filter(|&i| !folders.contains_key(&key(apps[i].1))).map(|i| (apps[i].0, vec![i], false));
    let mut top: Vec<(&str, Vec<usize>, bool)> = alone.collect();
    top.extend(folders.into_values().map(|v| (apps[v[0]].1, v, true)));
    top.sort_by_cached_key(|(name, v, _)| (letter(name).0, key(name), v[0]));
    let (mut out, mut last) = (vec![], None);
    for (name, mut v, folder) in top {
        let l = letter(name).1;
        if last != Some(l) {
            last = Some(l);
            out.push(Row::Letter(l));
        }
        if folder {
            let open = open.contains(name);
            out.push(Row::Folder { name: name.into(), count: v.len(), open });
            if !open {
                continue;
            }
            v.sort_by_cached_key(|&i| (key(apps[i].0), i));
        }
        out.extend(v.into_iter().map(|at| Row::App { at, inside: folder }));
    }
    out
}

/// The letters names begin with, each once and with the place of its first name.
pub fn letters<'a>(names: impl Iterator<Item = &'a str>) -> Vec<(char, usize)> {
    let mut out: Vec<(char, usize)> = vec![];
    for (i, n) in names.enumerate() {
        let l = letter(n).1;
        if !out.iter().any(|o| o.0 == l) {
            out.push((l, i));
        }
    }
    out
}

/// Which folder an app is in, from the shortcuts in the Start menu: their names, and their folders if they are in one.
/// A name that is found in more than one place belongs to none of them.
pub fn homes(shortcuts: Vec<(String, Option<String>)>) -> HashMap<String, String> {
    let mut out: HashMap<String, Option<String>> = HashMap::new();
    for (name, folder) in shortcuts {
        out.entry(name.to_lowercase()).and_modify(|f| *f = f.take().filter(|f| Some(f) == folder.as_ref())).or_insert(folder);
    }
    out.into_iter().filter_map(|(name, folder)| Some((name, folder?))).collect()
}

/// A Windows 11-style category group of installed apps.
#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    pub key: &'static str,
    pub apps: Vec<usize>,
}

fn classify(name: &str, id: &str, folder: &str) -> &'static str {
    let n = format!("{} {} {}", name.to_lowercase(), id.to_lowercase(), folder.to_lowercase());
    let has = |keys: &[&str]| keys.iter().any(|k| n.contains(k));
    if has(&[
        "claude", "codex", "antigravity", "gemini", "cursor", "visual studio", "vscode", "zcode", "opencode", "deepseek", "winc", "terminal", "powershell", "cmd", "git", "python", "rust",
        "node", "docker", "wsl", "beyond compare", "bcompare", "cc switch", "ccswitch", "magpie", "ollama", "comfyui", "mathematica", "origin", "matlab", "code", "developer", "sdk",
    ]) {
        return "AI & Dev";
    }
    if has(&[
        "qq", "weixin", "wechat", "微信", "telegram", "discord", "kook", "wemeet", "腾讯会议", "teams", "slack", "zoom", "skype", "feishu", "dingtalk", "钉钉", "飞书",
    ]) {
        return "Social";
    }
    if has(&[
        "chrome", "edge", "firefox", "brave", "opera", "browser", "浏览器", "ego", "clash", "tailscale", "crossdesk", "gameviewer", "uu远程", "localsend", "remote desktop", "mstsc", "vpn",
        "anydesk", "rustdesk", "todesk", "sunlogin", "向日葵", "rayburst", "aria2", "qbittorrent", "motrix", "fdm",
    ]) {
        return "Internet";
    }
    if has(&[
        "steam", "minecraft", "pcl2", "mumu", "模拟器", "wuthering", "鸣潮", "genshin", "原神", "dmm", "xbox", "playstation", "epic", "ubisoft", "ea app", "battle.net", "riot", "game", "游戏",
        "overwolf", "wegame",
    ]) {
        return "Games";
    }
    if has(&[
        "potplayer", "mpv", "vlc", "cloudmusic", "网易云", "kugou", "酷狗", "spotify", "music", "音乐", "paint", "photoshop", "premiere", "after effects", "adobe", "blender", "obs", "shutter",
        "parabolic", "snow shot", "picview", "formatfactory", "格式工厂", "剪映", "capcut", "ffmpeg", "audacity", "camera", "相机", "photos", "照片", "media", "视频", "截图",
    ]) {
        return "Media & Creative";
    }
    if has(&[
        "word", "excel", "powerpoint", "office", "outlook", "onenote", "obsidian", "notion", "pdf", "sumatra", "everything", "arke", "文件管理", "ecopaste", "剪贴板", "mail", "邮箱",
        "baidunetdisk", "百度网盘", "adrive", "阿里云盘", "onedrive", "skydrive", "calculator", "计算器", "notepad", "记事本", "calendar", "日历", "todo", "to do", "clock", "时钟", "weather",
        "天气", "sticky", "便笺", "translate", "翻译", "snip",
    ]) {
        return "Productivity";
    }
    if has(&[
        "settings", "设置", "control panel", "控制面板", "device manager", "设备管理器", "task manager", "任务管理器", "registry", "注册表", "services", "服务", "huorong", "火绒", "defender",
        "security", "安全", "lghub", "logitech", "afterburner", "vgn", "atk", "hecate", "razer", "nvidia", "amd", "intel", "winrar", "nanazip", "7-zip", "wiztree", "windirstat", "cleaner",
        "uninstall", "autohotkey", "simplewall", "unigetui", "store", "商店", "windows", "system", "系统", "smooth", "battery", "driver", "驱动", "backup", "备份", "disk", "磁盘",
    ]) {
        return "System";
    }
    "Other"
}

/// Group apps into Windows 11-style categories, preserving a stable display order and omitting empty categories.
pub fn categories(apps: &[(&str, &str, &str)]) -> Vec<Category> {
    const ORDER: [&str; 8] = ["AI & Dev", "Productivity", "Social", "Internet", "Media & Creative", "Games", "System", "Other"];
    let mut buckets: HashMap<&'static str, Vec<usize>> = HashMap::new();
    for (i, (name, id, folder)) in apps.iter().enumerate() {
        buckets.entry(classify(name, id, folder)).or_default().push(i);
    }
    let mut out = vec![];
    for &cat in &ORDER {
        if let Some(mut v) = buckets.remove(cat) {
            v.sort_by_cached_key(|&i| (key(apps[i].0), i));
            out.push(Category { key: cat, apps: v });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(apps: &[(&str, &str)], open: &[&str]) -> Vec<String> {
        let open = open.iter().map(|s| s.to_string()).collect();
        let line = |r| match r {
            Row::Letter(c) => format!("[{c}]"),
            Row::Folder { name, count, open } => format!("{}{name} {count}", if open { "v " } else { "> " }),
            Row::App { at, inside } => format!("{}{}", if inside { "  " } else { "" }, apps[at].0),
        };
        rows(apps, &open).into_iter().map(line).collect()
    }

    #[test]
    fn letters_and_folders() {
        let apps = [("Word", ""), ("ÁNYK", ""), ("Android Studio", "Android Studio"), ("Debuggable Package Manager", "Visual Studio"), ("7-Zip", "7-Zip"), ("Blend", "Visual Studio")];
        let closed = ["[#]", "7-Zip", "[A]", "Android Studio", "ÁNYK", "[V]", "> Visual Studio 2", "[W]", "Word"];
        assert_eq!(show(&apps, &[]), closed);
        assert_eq!(show(&apps, &["Visual Studio"])[6..9], ["v Visual Studio 2", "  Blend", "  Debuggable Package Manager"]);
        assert!(show(&[], &[]).is_empty());
    }
    #[test]
    fn other_writing() {
        assert_eq!(show(&[("微信", ""), ("Яндекс", ""), ("Zoom", ""), ("메모장", "")], &[]), ["[Z]", "Zoom", "[Я]", "Яндекс", "[…]", "微信", "메모장"]);
    }
    #[test]
    fn every_app_is_there_once() {
        let apps = [("a", "X"), ("b", "x"), ("c", "Y"), ("a", ""), ("", ""), ("a", "X")];
        let open = ["X".to_string()].into();
        let mut at: Vec<usize> = rows(&apps, &open).iter().filter_map(|r| if let Row::App { at, .. } = r { Some(*at) } else { None }).collect();
        at.sort();
        assert_eq!(at, [0, 1, 2, 3, 4, 5]);
    }
    #[test]
    fn a_letter_leads_to_its_first_app() {
        assert_eq!(letters(["7-Zip", "9x", "Ägypten", "Audio", "Édith", "Яндекс", "微信", "메모장"].into_iter()), [('#', 0), ('A', 2), ('E', 4), ('Я', 5), ('…', 6)]);
    }
    #[test]
    fn homes_of_apps() {
        let s = |n: &str, f: Option<&str>| (n.to_string(), f.map(str::to_string));
        let h = homes(vec![s("Excel", None), s("Blend", Some("VS")), s("blend", Some("VS")), s("Help", Some("VS")), s("Help", Some("Git")), s("Help", Some("Git")), s("Excel", Some("Office"))]);
        assert_eq!(h, [("blend".to_string(), "VS".to_string())].into());
    }
}
