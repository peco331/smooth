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

fn has_word(haystack: &str, word: &str) -> bool {
    let b = haystack.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || w.len() > b.len() {
        return false;
    }
    let mut from = 0;
    while let Some(rel) = haystack[from..].find(word) {
        let start = from + rel;
        let end = start + w.len();
        let left_ok = start == 0 || !b[start - 1].is_ascii_alphanumeric();
        let right_ok = end == b.len() || !b[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

fn classify(name: &str, id: &str, folder: &str) -> &'static str {
    let n = format!("{} {} {}", name.to_lowercase(), id.to_lowercase(), folder.to_lowercase());
    let name_l = name.to_lowercase();
    let id_l = id.to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| n.contains(k));
    let word = |keys: &[&str]| keys.iter().any(|k| has_word(&n, k));

    // 1. High-precision overrides to avoid cross-category false positives (e.g. Steam-installed tools, Acrobat vs Adobe Creative, Obsidian vs OBS).
    if has(&["obs studio", "shutter encoder", "formatfactory", "格式工厂", "ultimate vocal remover", "uvr_launcher"]) {
        return "Creative";
    }
    if has(&["adobe acrobat", "acrobatreader", "acrodist", "obsidian"]) {
        return "Office";
    }
    if has(&["moonlight"]) {
        return "Internet";
    }
    if has(&["magpie"]) {
        return "Productivity";
    }
    if has(&["lossless scaling", "mca selector", "r2modman", "r3nzskin"]) {
        return "Games";
    }
    if has(&["mcstudio", "我的世界开发者", "metaeditor", "windows app cert kit", "application verifier", "windows kits", "nsight", "cuda", "visual profiler"]) {
        return "Development";
    }

    // 2. AI tools.
    if has(&[
        "claude", "chatgpt", "codex", "antigravity", "gemini", "deepseek", "opencode", "zcode", "workbuddy", "lm studio", "lmstudio",
        "comfy desktop", "comfyui", "ollama", "cc switch", "ccswitch", "cursor", "copilot", "clicktodo", "单击以执行", "nextapi", "next api",
    ]) {
        return "AI";
    }

    // 3. Games & launchers (including store URI protocols and game companions).
    if id_l.starts_with("steam://")
        || id_l.starts_with("com.epicgames.launcher://")
        || id_l.starts_with("fevergames://")
        || id_l.starts_with("dmmgameplayer://")
        || has(&[
            "steam", "epic games", "epicgames", "dmmgameplayer", "wegame", "xbox", "gamingapp", "solitaire", "minecraft", "pcl2", "plain craft launcher",
            "prism launcher", "prismlauncher", "levilauncher", "axolotl launcher", "mumu", "模拟器", "米哈游", "mihoyo", "原神", "genshin", "鸣潮", "wuthering",
            "wuwa", "bettergi", "ok-ww", "ok-gi", "ok-ef", "leagueakari", "英雄联盟", "我的世界", "网易发烧游戏", "小黑盒", "潮鸣", "mc_tools",
            "pcr-link", "pcrtool", "pcr轴", "白银之城", "群青", "纪念碑谷", "monument valley", "双影奇境", "妹居物语", "梅染倾情", "counter-strike",
            "rainbow six", "totally accurate battle", "ubisoft", "battle.net", "riot", "overwolf", "game bar", "game cheats", "game save",
            "游戏",
        ])
        || word(&["dmm", "ea app", "game", "games"])
    {
        return "Games";
    }

    // 4. Social & communication.
    if has(&[
        "weixin", "wechat", "微信", "telegram", "discord", "kook", "wemeet", "腾讯会议", "teams", "slack", "zoom", "skype", "feishu", "dingtalk", "钉钉", "飞书",
        "google voice", "voice.google", "qzoneexport", "qq空间", "腾讯qq", "ntqq", "microsoftfamily",
    ]) || word(&["qq", "family"])
    {
        return "Social";
    }

    // 5. Internet, proxy, remote desktop & downloaders.
    if has(&[
        "chrome", "msedge", "microsoft edge", "firefox", "brave", "opera", "vivaldi", "browser", "浏览器", "egolite", "ego (lite)",
        "clash", "tailscale", "uu加速器", "代理流量", "crossdesk", "gameviewer", "uu远程", "moonlight", "localsend", "remote desktop", "远程桌面",
        "quickassist", "快速助手", "anydesk", "rustdesk", "todesk", "sunlogin", "向日葵", "qbittorrent", "motrix", "aria2", "rayburst",
        "parabolic", "网页视频下载", "云服务器", "console.cloud",
    ]) || word(&["vpn", "fdm", "mstsc", "apollo"])
    {
        return "Internet";
    }

    // 6. Creative, design, 3D, video/audio production & imaging.
    if has(&[
        "photoshop", "premiere", "after effects", "audition", "illustrator", "lightroom", "indesign", "cinema 4d", "maxon", "blender",
        "paint.net", "microsoft.paint", "画图", "3d 查看器", "3dviewer", "capcut", "剪映", "ffmpeg", "audacity", "picview", "图片查看",
        "microsoft.windowscamera", "相机", "microsoft.windows.photos", "照片", "team render",
    ]) || word(&["obs", "adobe"])
    {
        return "Creative";
    }

    // 7. Media playback & entertainment.
    if has(&[
        "potplayer", "cloudmusic", "网易云音乐", "kugou", "酷狗", "lx music", "myfreemp3", "spotify", "itunes", "zunevideo", "zunemusic",
        "mediaplayer", "电影和电视", "媒体播放器", "录音机", "soundrecorder", "kazumi", "jhentai", "mikutap", "ovomm", "音乐",
    ]) || word(&["mpv", "vlc", "music"])
    {
        return "Media";
    }

    // 8. Development & engineering tools.
    if has(&[
        "visual studio", "vscode", "winc", "windows terminal", "windowsterminal", "终端", "powershell", "命令提示符", "git bash", "git cmd", "git gui", "gitforwindows",
        "python", "idle (", "node.js", "nodejs", "rust", "docker", "beyond compare", "bcompare", "hyper-v", "odbc", "texlive", "tex live", "texworks", "dviout", "tlshell",
        "developer command prompt", "developer powershell", "native tools command prompt", "cross tools command prompt", "oracle.com/javase",
    ]) || word(&["git", "wsl", "cmd", "sdk", "jdk", "gcc", "clang", "cargo", "npm"])
    {
        return "Development";
    }

    // 9. Office, documents, notes, mail & scientific computing.
    if has(&[
        "microsoft.office", "libreoffice", "office tab", "onenote", "outlook", "sticky notes", "便笺", "记事本", "notepad", "notion",
        "sumatrapdf", "calibre", "e-book", "lrfviewer", "mailmaster", "网易邮箱", "白描", "文库文档",
        "matlab", "mathematica", "wolfram", "origin2021", "originlab", "axmath", "betterwmf", "spreadsheet compare",
    ]) || word(&["word", "excel", "powerpoint", "access", "publisher", "pdf", "mail"])
    {
        return "Office";
    }

    // 10. Productivity, files, archives, screenshots & desktop utilities.
    if has(&[
        "everything", "arke", "文件管理", "文件资源管理器", "microsoft.windows.explorer", "ecopaste", "剪贴板",
        "baidunetdisk", "百度网盘", "adrive", "阿里云盘", "onedrive", "skydrive",
        "calculator", "计算器", "windowsalarms", "时钟", "bingweather", "天气",
        "power automate", "powerautomate", "renamer", "windowresizer", "auto dark mode", "autodarkmode", "screenoff", "物理关屏",
        "snow shot", "snowshot", "screensketch", "截图工具", "winrar", "nanazip", "7-zip", "autohotkey", "窗口置顶", "鼠标连点",
        "ocs desktop", "metatrader", "translate", "翻译",
    ]) || word(&["todo", "snip"])
    {
        return "Productivity";
    }

    // 11. Hardware, peripherals, monitoring & mobile devices.
    if has(&[
        "nvidia", "physx", "amd", "intel", "lghub", "logitech", "atk v hub", "cn.vgn", "hecate", "razer", "playstation", "hidhide",
        "afterburner", "rivatuner", "rtss", "desktop overlay host", "realtek", "samsung magician", "batteryhub", "图吧工具箱", "tubawinui3",
        "imazing", "爱思助手", "i4tools", "iloader", "fancontrol", "openrgb",
    ]) || word(&["driver", "驱动", "battery"])
    {
        return "Hardware";
    }

    // 12. System, security, maintenance & accessibility.
    if has(&[
        "immersivecontrolpanel", "controlpanel", "控制面板", "windowsstore", "microsoft store", "argus", "任务管理", "任务计划",
        "huorong", "火绒", "sechealthui", "安全中心", "defender", "防火墙", "simplewall", "bcuninstaller", "display driver uninstaller",
        "fluentcleaner", "wiztree", "windirstat", "unigetui", "smooth", "vivetool", "windowsbackup", "windows 备份", "磁盘清理", "cleanmgr",
        "碎片整理", "dfrgui", "恢复驱动器", "recoverydrive", "事件查看器", "services.msc", "regedit", "注册表", "msconfig", "系统配置",
        "msinfo32", "系统信息", "资源监视器", "性能监视器", "计算机管理", "本地安全策略", "组件服务", "comexp", "内存诊断", "mdsched",
        "iscsi", "打印管理", "printmanagement", "回收站", "rundialog", "administrativetools", "windows 工具",
        "放大镜", "magnify", "讲述人", "narrator", "屏幕键盘", "实时字幕", "livecaptions", "语音访问", "voiceaccess", "步骤记录器",
        "字符映射表", "charmap", "传真和扫描", "gethelp", "获取帮助", "webexperiencehost",
    ]) || matches!(name_l.as_str(), "设置" | "服务" | "运行" | "入门" | "settings")
        || word(&["security", "cleaner", "uninstall", "system", "windows", "backup", "disk", "osk", "psr"])
    {
        return "System";
    }

    "Other"
}

/// Stable display order for Start menu categories.
pub const CATEGORY_KEYS: [&str; 12] = [
    "AI",
    "Development",
    "Office",
    "Productivity",
    "Social",
    "Internet",
    "Creative",
    "Media",
    "Games",
    "Hardware",
    "System",
    "Other",
];

/// Resolve an app's category key, respecting user overrides when valid.
pub fn category_of(name: &str, id: &str, folder: &str, overrides: &std::collections::BTreeMap<String, String>) -> &'static str {
    if let Some(custom) = overrides.get(id) {
        if let Some(&key) = CATEGORY_KEYS.iter().find(|&&k| k == custom) {
            return key;
        }
    }
    classify(name, id, folder)
}

/// One usage record from Windows Explorer's UserAssist registry counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UserAssistEntry {
    pub count: u32,
    pub focus_ms: u32,
    /// Unix UTC seconds of last execution, or 0 if unavailable.
    pub last: i64,
}

impl UserAssistEntry {
    pub fn merge(&mut self, other: Self) {
        self.count = self.count.max(other.count);
        self.focus_ms = self.focus_ms.max(other.focus_ms);
        self.last = self.last.max(other.last);
    }

    pub fn score(&self, now: i64) -> f64 {
        if self.count == 0 && self.focus_ms == 0 {
            return 0.0;
        }
        let age_days = if self.last > 0 { ((now - self.last).max(0) as f64) / 86_400.0 } else { 30.0 };
        let decay = 0.5_f64.powf(age_days / 14.0);
        let strength = (self.count as f64).ln_1p() * 0.9 + (self.focus_ms as f64 / 60_000.0).ln_1p() * 0.6;
        0.65 * decay * strength
    }
}

/// Aggregated Windows UserAssist usage lookup keyed by lowercased id/path and shortcut stem fallback.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserAssist {
    pub by_key: HashMap<String, UserAssistEntry>,
    pub by_name: HashMap<String, UserAssistEntry>,
}

impl UserAssist {
    pub fn insert_key(&mut self, key: &str, entry: UserAssistEntry) {
        if !key.is_empty() && (entry.count > 0 || entry.focus_ms > 0) {
            self.by_key.entry(key.to_lowercase()).and_modify(|e| e.merge(entry)).or_insert(entry);
        }
    }

    pub fn insert_name(&mut self, name: &str, entry: UserAssistEntry) {
        if !name.is_empty() && (entry.count > 0 || entry.focus_ms > 0) {
            self.by_name.entry(name.to_lowercase()).and_modify(|e| e.merge(entry)).or_insert(entry);
        }
    }

    /// Best matching UserAssist score for an app (direct `id`/`target` match preferred over shortcut stem fallback).
    pub fn score(&self, id: &str, target: &str, name: &str, now: i64) -> f64 {
        let mut direct = 0.0f64;
        if !id.is_empty() {
            if let Some(e) = self.by_key.get(&id.to_lowercase()) {
                direct = direct.max(e.score(now));
            }
        }
        if !target.is_empty() {
            if let Some(e) = self.by_key.get(&target.to_lowercase()) {
                direct = direct.max(e.score(now));
            }
        }
        if direct > 0.0 {
            return direct;
        }
        if !name.is_empty() {
            if let Some(e) = self.by_name.get(&name.to_lowercase()) {
                return e.score(now) * 0.75;
            }
        }
        0.0
    }
}

/// ROT13 decoder for Windows UserAssist registry value names (ASCII letters only).
pub fn rot13(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'A'..='Z' => ((c as u8 - b'A' + 13) % 26 + b'A') as char,
            'a'..='z' => ((c as u8 - b'a' + 13) % 26 + b'a') as char,
            _ => c,
        })
        .collect()
}

/// Parse a Windows 7/10/11 72-byte UserAssist binary counter blob.
pub fn parse_user_assist_entry(bytes: &[u8]) -> Option<UserAssistEntry> {
    if bytes.len() < 68 {
        return None;
    }
    let count = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    let focus_ms = u32::from_le_bytes(bytes[12..16].try_into().ok()?);
    let ft = u64::from_le_bytes(bytes[60..68].try_into().ok()?);
    const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;
    let last = if ft > FILETIME_UNIX_EPOCH { ((ft - FILETIME_UNIX_EPOCH) / 10_000_000) as i64 } else { 0 };
    if count == 0 && focus_ms == 0 {
        return None;
    }
    Some(UserAssistEntry { count, focus_ms, last })
}

/// Group apps into Windows 11-style categories, preserving a stable display order and omitting empty categories.
pub fn categories(apps: &[(&str, &str, &str)], overrides: &std::collections::BTreeMap<String, String>) -> Vec<Category> {
    categories_by_usage(apps, overrides, &[])
}

/// Aggregate frecency score of a category: sum of real usage scores (>= 0.5) so frequently
/// used categories float to the top, falling back to the highest sub-threshold tie-breaker
/// (e.g. pinned apps) only when the category has no recorded usage yet.
fn category_score(apps: &[usize], scores: &[f64]) -> f64 {
    let mut real = 0.0f64;
    let mut fallback = 0.0f64;
    for &i in apps {
        let s = scores.get(i).copied().filter(|x| x.is_finite() && *x > 0.0).unwrap_or(0.0);
        if s >= 0.5 {
            real += s;
        } else {
            fallback = fallback.max(s);
        }
    }
    if real > 0.0 {
        real
    } else {
        fallback
    }
}

/// Group apps into Windows 11-style categories, sorting both category cards (keeping `"Other"` last)
/// and apps within each category by descending frecency score with stable/alphabetical tie-breaking.
pub fn categories_by_usage(
    apps: &[(&str, &str, &str)],
    overrides: &std::collections::BTreeMap<String, String>,
    scores: &[f64],
) -> Vec<Category> {
    let mut buckets: HashMap<&'static str, Vec<usize>> = HashMap::new();
    for (i, (name, id, folder)) in apps.iter().enumerate() {
        buckets.entry(category_of(name, id, folder, overrides)).or_default().push(i);
    }
    let mut ranked: Vec<(bool, f64, usize, Category)> = vec![];
    for (order, &cat) in CATEGORY_KEYS.iter().enumerate() {
        if let Some(mut v) = buckets.remove(cat) {
            v.sort_by(|&a, &b| {
                let sa = scores.get(a).copied().filter(|x| x.is_finite()).unwrap_or(0.0);
                let sb = scores.get(b).copied().filter(|x| x.is_finite()).unwrap_or(0.0);
                sb.total_cmp(&sa)
                    .then_with(|| key(apps[a].0).cmp(&key(apps[b].0)))
                    .then_with(|| a.cmp(&b))
            });
            let cat_score = category_score(&v, scores);
            ranked.push((cat == "Other", cat_score, order, Category { key: cat, apps: v }));
        }
    }
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.total_cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));
    ranked.into_iter().map(|(_, _, _, cat)| cat).collect()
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
    #[test]
    fn categories_separate_tricky_apps() {
        let apps = [
            ("Obsidian", "md.obsidian", ""),
            ("Adobe Acrobat", "AcrobatReader", ""),
            ("Adobe Photoshop 2026", r"D:\Adobe\Photoshop.exe", ""),
            ("OBS Studio", "steam://rungameid/1905180", ""),
            ("Counter-Strike Global Offensive", "steam://rungameid/4465480", ""),
            ("DMMGamePlayer", "com.dmm.dmmgameplayer5", ""),
            ("Lossless Scaling", "steam://rungameid/993090", ""),
            ("Claude", "AnthropicPBC.Claude!Claude", ""),
            ("Visual Studio Code", "Microsoft.VisualStudioCode", ""),
            ("PotPlayer 64 bit", r"D:\PotPlayer\PotPlayerMini64.exe", ""),
            ("BatteryHub Taskbar", r"C:\BatteryHub\batteryhub-taskbar.exe", ""),
            ("Clash Verge", "io.github.clash-verge-rev.clash-verge-rev", ""),
            ("Everything", r"D:\Programs\Everything\Everything.exe", ""),
            ("Magpie", r"D:\Programs\magpie\magpie.exe", ""),
            ("Moonlight", r"C:\Program Files\Moonlight Game Streaming\Moonlight.exe", ""),
            ("任务管理 - Argus", "dev.argus.taskmanager", ""),
            ("QQ", r"D:\Tencent\NTQQ\QQ.exe", ""),
        ];
        let empty = std::collections::BTreeMap::new();
        let cats = categories(&apps, &empty);
        let of = |name: &str| cats.iter().find(|c| c.apps.iter().any(|&i| apps[i].0 == name)).map(|c| c.key);
        assert_eq!(of("Obsidian"), Some("Office"));
        assert_eq!(of("Adobe Acrobat"), Some("Office"));
        assert_eq!(of("Adobe Photoshop 2026"), Some("Creative"));
        assert_eq!(of("OBS Studio"), Some("Creative"));
        assert_eq!(of("Counter-Strike Global Offensive"), Some("Games"));
        assert_eq!(of("DMMGamePlayer"), Some("Games"));
        assert_eq!(of("Lossless Scaling"), Some("Games"));
        assert_eq!(of("Claude"), Some("AI"));
        assert_eq!(of("Visual Studio Code"), Some("Development"));
        assert_eq!(of("PotPlayer 64 bit"), Some("Media"));
        assert_eq!(of("BatteryHub Taskbar"), Some("Hardware"));
        assert_eq!(of("Clash Verge"), Some("Internet"));
        assert_eq!(of("Moonlight"), Some("Internet"));
        assert_eq!(of("Everything"), Some("Productivity"));
        assert_eq!(of("Magpie"), Some("Productivity"));
        assert_eq!(of("任务管理 - Argus"), Some("System"));
        assert_eq!(of("QQ"), Some("Social"));

        // Manual user override moves an app to another category.
        let overrides = std::collections::BTreeMap::from([(r"D:\Programs\magpie\magpie.exe".into(), "Games".into())]);
        let custom = categories(&apps, &overrides);
        let of_custom = |name: &str| custom.iter().find(|c| c.apps.iter().any(|&i| apps[i].0 == name)).map(|c| c.key);
        assert_eq!(of_custom("Magpie"), Some("Games"));
    }

    #[test]
    fn categories_sort_by_usage_frecency_then_alphabetical() {
        let apps = [
            ("Application Verifier", "appverif", ""),
            ("Beyond Compare", "bcompare", ""),
            ("Visual Studio Code", "Microsoft.VisualStudioCode", ""),
            ("Windows Terminal", "Microsoft.WindowsTerminal", ""),
            ("Git Bash", "gitbash", ""),
        ];
        let scores = [0.0, f64::NAN, 3.5, 8.2, 0.0];
        let empty = std::collections::BTreeMap::new();
        let cats = categories_by_usage(&apps, &empty, &scores);
        assert_eq!(cats.len(), 1);
        let names: Vec<&str> = cats[0].apps.iter().map(|&i| apps[i].0).collect();
        assert_eq!(names, ["Windows Terminal", "Visual Studio Code", "Application Verifier", "Beyond Compare", "Git Bash"]);
    }

    #[test]
    fn category_cards_sort_by_usage_keeping_other_last() {
        let apps = [
            ("Claude", "AnthropicPBC.Claude!Claude", ""),
            ("QQ", r"D:\Tencent\NTQQ\QQ.exe", ""),
            ("Google Chrome", "Chrome", ""),
            ("Custom Mystery App", "mystery.app", ""),
            ("Visual Studio Code", "Microsoft.VisualStudioCode", ""),
        ];
        // Social > Internet > Development (pin-only 0.30) > AI (0.0); Other stays last despite high score.
        let scores = [0.0, 9.0, 5.0, 20.0, 0.30];
        let empty = std::collections::BTreeMap::new();
        let cats = categories_by_usage(&apps, &empty, &scores);
        let keys: Vec<&str> = cats.iter().map(|c| c.key).collect();
        assert_eq!(keys, ["Social", "Internet", "Development", "AI", "Other"]);
    }

    #[test]
    fn user_assist_decodes_rot13_and_scores_entries() {
        assert_eq!(rot13("Puebzr"), "Chrome");
        assert_eq!(rot13("P:\\Cebtenz Svyrf\\Ncc.rkr"), "C:\\Program Files\\App.exe");
        assert_eq!(rot13("{7P5N40RS}\\Ncc.rkr"), "{7C5A40EF}\\App.exe");

        let mut blob = [0u8; 72];
        blob[4..8].copy_from_slice(&12u32.to_le_bytes());
        blob[12..16].copy_from_slice(&300_000u32.to_le_bytes());
        let now = 1_798_700_000i64;
        let ft = (now as u64 + 11_644_473_600) * 10_000_000;
        blob[60..68].copy_from_slice(&ft.to_le_bytes());
        let entry = parse_user_assist_entry(&blob).unwrap();
        assert_eq!((entry.count, entry.focus_ms, entry.last), (12, 300_000, now));

        let mut ua = UserAssist::default();
        ua.insert_key("Chrome", entry);
        ua.insert_name("酷狗音乐", UserAssistEntry { count: 4, focus_ms: 0, last: now });
        assert!(ua.score("chrome", "", "Google Chrome", now) > ua.score("kugou", "", "酷狗音乐", now));
        assert!(ua.score("kugou", "", "酷狗音乐", now) > 0.0);
        assert_eq!(ua.score("unknown", "", "Unknown", now), 0.0);
    }
}
