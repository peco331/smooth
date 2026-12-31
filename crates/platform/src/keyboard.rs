//! The languages of the keyboard: which there are, which one the window in front is typed into with, and changing it.
use crate::util::{hwnd, text};
use crate::Post;
use smooth_core::keyboard::{label, next, sign, writes_two_ways, Layout};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const LAYOUTS: &str = r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts";
const TIP_ROOT: &str = r"SOFTWARE\Microsoft\CTF\TIP";
const ASSEMBLIES_ROOT: &str = r"Software\Microsoft\CTF\Assemblies";
const TIP_KEYBOARD_CAT: &str = "{34745C63-B2F0-4784-8B67-5E12C8701A31}";
const TSF_TAG: isize = 1isize << 62;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub window: isize,
    pub layouts: Vec<Layout>,
    /// The one in use, always one of these.
    pub id: isize,
    /// What an input method is writing.
    pub sign: Option<&'static str>,
    /// The window cannot be told what to type with. That is so with programs that run as administrator.
    pub refused: bool,
}
impl Now {
    pub fn layout(&self) -> Option<&Layout> {
        self.layouts.iter().find(|l| l.id == self.id)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    id: isize,
    langid: u16,
    tsf: Option<(GUID, GUID)>,
    hkl: isize,
    name: String,
    icon: String,
}

fn tsf_id(langid: u16, clsid: &GUID, profile: &GUID) -> isize {
    let mut h: u64 = 0xcbf29ce484222325;
    for g in [clsid, profile] {
        for b in g.to_u128().to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    let upper = ((h & 0x0000_3FFF_FFFF_FFFF) as isize) << 16;
    TSF_TAG | upper | (langid as isize)
}

fn format_guid(g: &GUID) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1, g.data2, g.data3, g.data4[0], g.data4[1], g.data4[2], g.data4[3], g.data4[4], g.data4[5], g.data4[6], g.data4[7]
    )
}

fn parse_guid(s: &str) -> Option<GUID> {
    let s = s.trim().trim_start_matches('{').trim_end_matches('}');
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 5 || parts[3].len() != 4 || parts[4].len() != 12 {
        return None;
    }
    let d1 = u32::from_str_radix(parts[0], 16).ok()?;
    let d2 = u16::from_str_radix(parts[1], 16).ok()?;
    let d3 = u16::from_str_radix(parts[2], 16).ok()?;
    let mut d4 = [0u8; 8];
    d4[0] = u8::from_str_radix(&parts[3][0..2], 16).ok()?;
    d4[1] = u8::from_str_radix(&parts[3][2..4], 16).ok()?;
    for i in 0..6 {
        d4[2 + i] = u8::from_str_radix(&parts[4][i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(GUID::from_values(d1, d2, d3, d4))
}

fn expand_env(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let mut buf = vec![0u16; 1024];
    let n = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(s), Some(&mut buf)) };
    if n > 0 && (n as usize) <= buf.len() {
        text(&buf)
    } else {
        s.to_string()
    }
}

fn tip_registry_info(langid: u16, clsid: &GUID, profile: &GUID) -> (Option<String>, String) {
    let path = format!(r"{TIP_ROOT}\{}\LanguageProfile\0x{langid:08x}\{}", format_guid(clsid), format_guid(profile));
    let desc = crate::util::reg_text(HKEY_LOCAL_MACHINE, &path, "Description").filter(|s| !s.is_empty());
    let icon = crate::util::reg_text(HKEY_LOCAL_MACHINE, &path, "IconFile")
        .map(|f| expand_env(f.trim()))
        .filter(|f| !f.is_empty() && std::path::Path::new(f).is_file())
        .map(|f| {
            let idx = crate::util::reg_u32(HKEY_LOCAL_MACHINE, &path, "IconIndex").map(|v| v as i32).unwrap_or(0);
            format!("{f},{idx}")
        })
        .unwrap_or_default();
    (desc, icon)
}

fn tsf_mgr() -> Option<(ITfInputProcessorProfileMgr, ITfInputProcessorProfiles)> {
    unsafe {
        let mgr: ITfInputProcessorProfileMgr = CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER).ok()?;
        let profiles: ITfInputProcessorProfiles = mgr.cast().ok()?;
        Some((mgr, profiles))
    }
}

fn raw_hkl_ids() -> Vec<isize> {
    let mut all = [HKL::default(); 64];
    let n = unsafe { GetKeyboardLayoutList(Some(&mut all)) };
    all[..n.clamp(0, 64) as usize].iter().map(|k| k.0 as isize).collect()
}

fn enumerate_entries(mgr: Option<&(ITfInputProcessorProfileMgr, ITfInputProcessorProfiles)>) -> Vec<Entry> {
    let hkls = raw_hkl_ids();
    let mut entries: Vec<Entry> = vec![];
    if let Some((mgr, profiles)) = mgr {
        unsafe {
            if let Ok(en) = mgr.EnumProfiles(0) {
                let mut buf = [TF_INPUTPROCESSORPROFILE::default(); 16];
                loop {
                    let mut fetched = 0u32;
                    let hr = en.Next(&mut buf, &mut fetched);
                    if fetched == 0 {
                        break;
                    }
                    for p in &buf[..fetched as usize] {
                        if p.dwFlags & TF_IPP_FLAG_ENABLED == 0 {
                            continue;
                        }
                        if p.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR && p.catid == GUID_TFCAT_TIP_KEYBOARD {
                            let id = tsf_id(p.langid, &p.clsid, &p.guidProfile);
                            if entries.iter().any(|e| e.id == id) {
                                continue;
                            }
                            let (reg_desc, icon) = tip_registry_info(p.langid, &p.clsid, &p.guidProfile);
                            let com_desc = profiles
                                .GetLanguageProfileDescription(&p.clsid, p.langid, &p.guidProfile)
                                .ok()
                                .map(|b| b.to_string())
                                .filter(|s| !s.is_empty());
                            let name = com_desc.or(reg_desc).unwrap_or_default();
                            let hkl = hkls
                                .iter()
                                .copied()
                                .find(|h| (*h as u32 & 0xFFFF) as u16 == p.langid)
                                .unwrap_or((((p.langid as u32) << 16) | (p.langid as u32)) as i32 as isize);
                            entries.push(Entry { id, langid: p.langid, tsf: Some((p.clsid, p.guidProfile)), hkl, name, icon });
                        } else if p.dwProfileType == TF_PROFILETYPE_KEYBOARDLAYOUT && !p.hkl.is_invalid() {
                            let id = p.hkl.0 as isize;
                            if entries.iter().any(|e| e.id == id) {
                                continue;
                            }
                            entries.push(Entry { id, langid: p.langid, tsf: None, hkl: id, name: String::new(), icon: String::new() });
                        }
                    }
                    if hr.is_err() || (fetched as usize) < buf.len() {
                        break;
                    }
                }
            }
        }
    }
    // Keep any raw HKL not represented by a TSF entry (or if COM wasn't initialized).
    for hkl in hkls {
        let langid = (hkl as u32 & 0xFFFF) as u16;
        let covered = entries.iter().any(|e| e.id == hkl || (e.tsf.is_some() && e.langid == langid));
        if !covered {
            entries.push(Entry { id: hkl, langid, tsf: None, hkl, name: String::new(), icon: String::new() });
        }
    }
    entries
}

/// The numbers of the layouts the user can choose from. Quick enough to ask at any time.
pub fn ids() -> Vec<isize> {
    let entries = enumerate_entries(tsf_mgr().as_ref());
    if entries.is_empty() {
        raw_hkl_ids()
    } else {
        entries.into_iter().map(|e| e.id).collect()
    }
}

fn locale(id: isize, what: u32) -> String {
    let (mut name, mut b) = ([0u16; 85], [0u16; 128]);
    unsafe {
        if LCIDToLocaleName(id as u32 & 0xFFFF, Some(&mut name), 0) == 0 || GetLocaleInfoEx(PCWSTR(name.as_ptr()), what, Some(&mut b)) == 0 {
            return String::new();
        }
    }
    text(&b)
}
/// The key in the registry that belongs to a layout. Its number holds the end of the name, or a number given to
/// further keyboards of a language, or it is the whole name of an older input method.
fn key(id: isize) -> Option<String> {
    let (id, which) = (id as u32, id as u32 >> 16);
    match which >> 12 {
        0xE => Some(format!("{id:08x}")),
        0xF => crate::util::reg_keys(HKEY_LOCAL_MACHINE, LAYOUTS)
            .into_iter()
            .find(|k| crate::util::reg_text(HKEY_LOCAL_MACHINE, &format!(r"{LAYOUTS}\{k}"), "Layout Id").and_then(|v| u32::from_str_radix(&v, 16).ok()) == Some(which & 0xFFF)),
        _ => Some(format!("{which:08x}")),
    }
}
/// What tells two keyboards of one language apart, like “Polish (214)”.
fn keyboard(id: isize) -> Option<String> {
    let path = format!(r"{LAYOUTS}\{}", key(id)?);
    let mut b = [0u16; 256];
    let translated = unsafe {
        let mut k = HKEY::default();
        RegOpenKeyExW(HKEY_LOCAL_MACHINE, &HSTRING::from(&path), None, KEY_READ, &mut k).ok().ok()?;
        let r = RegLoadMUIStringW(k, w!("Layout Display Name"), Some(PWSTR(b.as_mut_ptr())), size_of_val(&b) as u32, None, 0, None);
        let _ = RegCloseKey(k);
        r.is_ok()
    };
    if translated {
        Some(text(&b))
    } else {
        crate::util::reg_text(HKEY_LOCAL_MACHINE, &path, "Layout Text")
    }
}
#[cfg(test)]
fn list(ids: &[isize]) -> Vec<Layout> {
    let entries: Vec<Entry> = ids
        .iter()
        .map(|&id| Entry { id, langid: (id as u32 & 0xFFFF) as u16, tsf: None, hkl: id, name: String::new(), icon: String::new() })
        .collect();
    list_entries(&entries)
}

fn list_entries(entries: &[Entry]) -> Vec<Layout> {
    let one = |e: &Entry| Layout {
        id: e.id,
        language: locale(e.id, LOCALE_SISO639LANGNAME),
        region: locale(e.id, LOCALE_SISO3166CTRYNAME),
        icon: e.icon.clone(),
        ..Default::default()
    };
    let mut all: Vec<Layout> = entries.iter().map(one).collect();
    let named: Vec<(String, bool)> = all
        .iter()
        .map(|l| {
            let alone = all.iter().filter(|o| o.language == l.language).count() == 1;
            let twice = entries.iter().filter(|e| e.langid == l.id as u16).count() > 1;
            (locale(l.id, if alone { LOCALE_SLOCALIZEDLANGUAGENAME } else { LOCALE_SLOCALIZEDDISPLAYNAME }), twice)
        })
        .collect();
    for ((l, e), (name, twice)) in all.iter_mut().zip(entries).zip(named) {
        if !e.name.is_empty() {
            l.name = e.name.clone();
        } else {
            let keys = if twice || name.is_empty() { keyboard(l.id) } else { None };
            l.name = [Some(name).filter(|n| !n.is_empty()), keys].into_iter().flatten().collect::<Vec<_>>().join(", ");
        }
        if l.language.is_empty() {
            // A language Windows has no code for.
            l.language = l.name.chars().take(2).collect();
        }
    }
    label(&mut all);
    all
}

fn assembly_active(langid: u16, entries: &[Entry]) -> Option<isize> {
    let path = format!(r"{ASSEMBLIES_ROOT}\0x{langid:08x}\{TIP_KEYBOARD_CAT}");
    let clsid = parse_guid(&crate::util::reg_text(HKEY_CURRENT_USER, &path, "Default")?)?;
    let profile = parse_guid(&crate::util::reg_text(HKEY_CURRENT_USER, &path, "Profile")?)?;
    let id = tsf_id(langid, &clsid, &profile);
    entries.iter().find(|e| e.id == id).map(|e| e.id)
}

fn active_id(hkl: isize, entries: &[Entry], mgr: Option<&(ITfInputProcessorProfileMgr, ITfInputProcessorProfiles)>) -> isize {
    let langid = (hkl as u32 & 0xFFFF) as u16;
    if let Some((mgr, _)) = mgr {
        let mut p = TF_INPUTPROCESSORPROFILE::default();
        if unsafe { mgr.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut p) }.is_ok() {
            if p.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR && p.langid == langid {
                let id = tsf_id(p.langid, &p.clsid, &p.guidProfile);
                if entries.iter().any(|e| e.id == id) {
                    return id;
                }
            } else if p.dwProfileType == TF_PROFILETYPE_KEYBOARDLAYOUT && !p.hkl.is_invalid() && p.hkl.0 as isize == hkl && entries.iter().any(|e| e.id == hkl) {
                return hkl;
            }
        }
    }
    if entries.iter().any(|e| e.tsf.is_some() && e.langid == langid) {
        if let Some(id) = assembly_active(langid, entries) {
            return id;
        }
    }
    if entries.iter().any(|e| e.id == hkl) {
        return hkl;
    }
    entries.iter().find(|e| e.langid == langid).map_or(hkl, |e| e.id)
}

/// The part of a window that is typed into, and the thread whose keyboard counts there.
fn typed_into(h: HWND) -> (HWND, u32) {
    unsafe {
        let thread = |w| GetWindowThreadProcessId(w, None);
        let own = thread(h);
        if own == 0 {
            // It is gone. Asked about no thread, Windows would tell about whatever is in front.
            return (h, 0);
        }
        if crate::wins::class(h) == "ConsoleWindowClass" {
            // Windows says that a console belongs to the program in it, which has no keyboard. Whoever draws it has one,
            // and the window of the input method is theirs.
            let ime = ImmGetDefaultIMEWnd(h);
            return (h, thread(if ime.is_invalid() { h } else { ime }));
        }
        // Apps from the Store have a frame that belongs to somebody else.
        let mut i = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let focus = GetGUIThreadInfo(own, &mut i).ok().map(|_| i.hwndFocus).filter(|f| !f.is_invalid() && *f != h);
        let to = focus.or_else(|| FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None).ok()).unwrap_or(h);
        (to, thread(to))
    }
}
fn layout(thread: u32) -> Option<isize> {
    let k = unsafe { GetKeyboardLayout(thread) };
    (thread != 0 && !k.is_invalid()).then_some(k.0 as isize)
}
/// Ask the input method of a window whether it is on, and how it writes. A program that hangs is not waited for.
fn mode(h: HWND) -> Option<(bool, u32)> {
    const OPEN: usize = 5;
    const MODE: usize = 1;
    unsafe {
        let ime = ImmGetDefaultIMEWnd(h);
        let ask = |what| {
            let mut answer = 0;
            let sent = SendMessageTimeoutW(ime, WM_IME_CONTROL, WPARAM(what), LPARAM(0), SMTO_ABORTIFHUNG, 100, Some(&mut answer));
            (sent.0 != 0).then_some(answer)
        };
        (!ime.is_invalid()).then_some(())?;
        Some((ask(OPEN)? != 0, ask(MODE)? as u32))
    }
}

/// Let a window type with another layout or TSF input method. False if it cannot be told.
fn choose(h: isize, to: isize, entries: &[Entry], mgr: Option<&(ITfInputProcessorProfileMgr, ITfInputProcessorProfiles)>) -> bool {
    let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
    let h = hwnd(h);
    unsafe {
        // A menu of ours may only just be giving the keyboard back.
        for _ in 0..20 {
            if GetForegroundWindow() == h {
                break;
            }
            wait(25);
        }
        let (part, thread) = typed_into(h);
        let entry = entries.iter().find(|e| e.id == to);
        let mut activated = false;
        if let (Some(e), Some((mgr, _))) = (entry, mgr) {
            let flags = TF_IPPMF_FORSESSION | TF_IPPMF_ENABLEPROFILE;
            let r = match e.tsf {
                Some((clsid, profile)) => mgr.ActivateProfile(TF_PROFILETYPE_INPUTPROCESSOR, e.langid, &clsid, &profile, HKL::default(), flags),
                None => mgr.ActivateProfile(TF_PROFILETYPE_KEYBOARDLAYOUT, e.langid, &GUID::zeroed(), &GUID::zeroed(), HKL(e.hkl as _), flags),
            };
            activated = r.is_ok();
        }
        let target_hkl = entry.map_or(to, |e| e.hkl);
        if target_hkl & TSF_TAG == 0 {
            let need_hkl = !activated || layout(thread).map(|cur| (cur as u32 & 0xFFFF) != (target_hkl as u32 & 0xFFFF)).unwrap_or(true);
            if need_hkl {
                let ask = |w| PostMessageW(Some(w), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(target_hkl)).is_ok();
                if !ask(part) {
                    return activated;
                }
                wait(80);
                // Some fields keep the question to themselves.
                return activated || part == h || layout(thread) == Some(target_hkl) || ask(h);
            }
        }
        activated
    }
}

pub enum Ask {
    /// See what this window is typed into with, once it had time to change.
    Look(isize),
    Choose(isize, isize),
    /// The layout so many places further.
    Next(isize, i32),
}
/// Tells what the keyboard types, whenever it is asked and something is new. Sleeps in between, and ends with the sender.
pub fn start(post: Post<Now>) -> Sender<Ask> {
    // A change comes a moment after the keys for it, and with an input method a longer one.
    const LOOKS: [u64; 2] = [60, 240];
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("keyboard".into()).stack_size(512 * 1024).spawn(move || {
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        let mgr = tsf_mgr();
        let mut entries;
        let mut now = Now::default();
        let (mut window, mut looks) = (0, LOOKS.len());
        loop {
            let ask = match LOOKS.get(looks) {
                Some(ms) => rx.recv_timeout(Duration::from_millis(*ms)),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let mut new = now.clone();
            match ask {
                Err(RecvTimeoutError::Disconnected) => break,
                Ok(ask) => {
                    entries = enumerate_entries(mgr.as_ref());
                    let (h, to) = match ask {
                        Ask::Look(h) => (h, None),
                        Ask::Choose(h, id) => (h, Some(id)),
                        Ask::Next(h, by) => {
                            let all: Vec<isize> = entries.iter().map(|e| e.id).collect();
                            let cur = layout(typed_into(hwnd(h)).1).map(|k| active_id(k, &entries, mgr.as_ref()));
                            (h, cur.and_then(|c| next(&all, c, by)))
                        }
                    };
                    (window, looks) = (h, 0);
                    if let Some(id) = to {
                        new.refused = !choose(h, id, &entries, mgr.as_ref());
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    looks += 1;
                    new.refused = false;
                    let (part, thread) = typed_into(hwnd(window));
                    // Nothing for a window that is gone, so nobody is asked about it either.
                    if let Some(k) = layout(thread) {
                        entries = enumerate_entries(mgr.as_ref());
                        let active = active_id(k, &entries, mgr.as_ref());
                        if !entries.iter().any(|e| e.id == active) {
                            entries.push(Entry { id: active, langid: (active as u32 & 0xFFFF) as u16, tsf: None, hkl: k, name: String::new(), icon: String::new() });
                        }
                        let layouts = list_entries(&entries);
                        if new.layouts != layouts {
                            new.layouts = layouts;
                        }
                        let mode = if writes_two_ways(active) { mode(part) } else { None };
                        (new.window, new.id, new.sign) = (window, active, mode.and_then(|(on, bits)| sign(active, on, bits)));
                    }
                }
            }
            if new != now {
                now = new;
                post(now.clone());
            }
        }
        drop(mgr);
        if com {
            unsafe { CoUninitialize() };
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::id;
    #[test]
    fn languages_and_keyboards_have_names() {
        // Numbers are sign-extended; this is the international keyboard of the United States.
        let all = list(&[0x0409_0409, 0xF001_0409u32 as i32 as isize, 0x0415_0415]);
        assert_eq!(all.iter().map(|l| l.short.as_str()).collect::<Vec<_>>(), ["EN", "EN²", "PL"]);
        assert_eq!((all[2].language.as_str(), all[2].region.as_str()), ("pl", "PL"));
        assert!(!all[2].name.is_empty() && !all[2].name.contains(['(', ',']), "one word is enough for the only one: {}", all[2].name);
        assert!(all[0].name.contains(", ") && all[1].name.contains(", ") && all[0].name != all[1].name);
    }
    #[test]
    fn every_kind_of_layout_is_found_in_the_registry() {
        assert_eq!(key(0x0415_0415).as_deref(), Some("00000415"));
        assert_eq!(key(0xF001_0409u32 as i32 as isize).as_deref(), Some("00020409"));
        assert_eq!(key(0xE001_0411u32 as i32 as isize).as_deref(), Some("e0010411"));
    }
    #[test]
    fn a_window_that_is_gone_says_nothing() {
        let (part, thread) = typed_into(hwnd(0x7FFF_FFF0));
        assert_eq!((id(part), thread, layout(thread)), (0x7FFF_FFF0, 0, None));
        assert!(!ids().is_empty());
    }
    #[test]
    fn tsf_profiles_keep_langid_and_parse_guids() {
        let c = parse_guid("{9D2B2E2B-3C93-4D2F-9D35-6EEB85F0D2B0}").unwrap();
        let p = parse_guid("{2B4D4B3A-4D4F-4C0A-8E66-7F771A2B9C10}").unwrap();
        assert_eq!(format_guid(&c), "{9D2B2E2B-3C93-4D2F-9D35-6EEB85F0D2B0}");
        let id = tsf_id(0x0804, &c, &p);
        assert!(id & TSF_TAG != 0);
        assert!(writes_two_ways(id));
        assert_eq!(sign(id, true, 1), Some("中"));
        assert_eq!(sign(id, true, 0), Some("英"));
    }
    #[test]
    fn live_tsf_enumeration_works() {
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        let mgr = tsf_mgr();
        let entries = enumerate_entries(mgr.as_ref());
        let layouts = list_entries(&entries);
        for l in &layouts {
            println!("TSF layout: id={:#x} short={} name={} icon={}", l.id, l.short, l.name, l.icon);
        }
        assert!(!layouts.is_empty());
        drop(mgr);
        if com {
            unsafe { CoUninitialize() };
        }
    }
}
