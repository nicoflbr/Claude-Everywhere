//! New versions from the project's releases on GitHub.
//! Nothing is asked or loaded unless the user clicked the button or switched automatic updates on.
//! Only the name of the program goes out. The setup has to match the SHA-256 that GitHub publishes.
use crate::{App, store, win};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows::core::{HSTRING, PCWSTR, w};

pub const PAGE: &str = "https://github.com/nicoflbr/Claude-Everywhere/releases/latest";
const LATEST: &str = "https://api.github.com/repos/nicoflbr/Claude-Everywhere/releases/latest";
const FIRST: Duration = Duration::from_secs(15);
const AGAIN: Duration = Duration::from_secs(6 * 3600);
const MAX_ANSWER: usize = 2 << 20;
const MAX_SETUP: usize = 100 << 20;
/// An automatic update that did not work is not tried forever.
const MAX_TRIES: u32 = 2;

pub type Version = [u32; 3];

/// "v1.10.2" to [1, 10, 2].
fn number(s: &str) -> Option<Version> {
    let parts: Vec<&str> = s.strip_prefix('v').unwrap_or(s).split('.').collect();
    let mut v = [0; 3];
    if parts.len() != 3 {
        return None;
    }
    for (n, p) in v.iter_mut().zip(parts) {
        // `parse` alone would accept a sign.
        *n = p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok())??;
    }
    Some(v)
}

pub fn name(v: Version) -> String {
    format!("{}.{}.{}", v[0], v[1], v[2])
}

#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub version: Version,
    /// Address and SHA-256; without a hash the setup is not used.
    pub setup: Option<(String, String)>,
}

/// What the window shows.
#[derive(Clone, Default)]
pub struct View {
    pub busy: bool,
    pub message: Option<String>,
    pub found: Option<Found>,
    /// The setup is loaded and checked.
    pub ready: bool,
    /// Automatic installation of this version was given up.
    pub failed: bool,
}

/// The loaded setup, kept for the next start.
#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    version: String,
    sha256: String,
    tries: u32,
}

type Load = dyn Fn(&str, usize) -> Result<Vec<u8>, String> + Send + Sync;
type Run = dyn Fn(&Path, &[String]) -> bool + Send + Sync;

pub struct Updater {
    /// Made by the setup. The portable version is updated by hand.
    pub installed: bool,
    /// The user ended the program. An end for other reasons, such as the uninstaller, installs nothing.
    pub quit: AtomicBool,
    folder: PathBuf,
    current: Version,
    load: Box<Load>,
    run: Box<Run>,
    /// Held while loading or installing. Never take the state of the app with `view` locked.
    work: Mutex<()>,
    view: Mutex<View>,
    looked: Mutex<Option<Instant>>,
    started: AtomicBool,
}

impl Default for Updater {
    fn default() -> Self {
        let installed = std::env::current_exe().is_ok_and(|e| e.with_file_name("unins000.exe").is_file());
        let run = |setup: &Path, args: &[String]| std::process::Command::new(setup).args(args).spawn().is_ok();
        Self::new(store::cache_dir().join("updates"), installed, env!("CARGO_PKG_VERSION"), Box::new(fetch), Box::new(run))
    }
}

impl Updater {
    fn new(folder: PathBuf, installed: bool, current: &str, load: Box<Load>, run: Box<Run>) -> Self {
        Self {
            installed,
            quit: AtomicBool::new(false),
            folder,
            current: number(current).unwrap_or_default(),
            load,
            run,
            work: Mutex::new(()),
            view: Mutex::default(),
            looked: Mutex::new(None),
            started: AtomicBool::new(false),
        }
    }

    pub fn view(&self) -> View {
        self.view.lock().unwrap().clone()
    }

    #[cfg(test)]
    pub fn show(&self, view: View) {
        *self.view.lock().unwrap() = view;
    }

    /// Looks for a newer version, and loads it if `load` is set. Without `tell` a failure stays silent.
    fn look(&self, load: bool, tell: bool) {
        let _work = self.work.lock().unwrap();
        *self.looked.lock().unwrap() = Some(Instant::now());
        self.view.lock().unwrap().busy = true;
        let result = self.check().and_then(|found| match found {
            Some(f) if load && self.installed && f.setup.is_some() && self.tries(&f) < MAX_TRIES => self.prepare(&f),
            _ => Ok(()),
        });
        let mut v = self.view.lock().unwrap();
        v.busy = false;
        match result {
            Ok(()) if v.found.is_some() => v.message = None,
            Ok(()) if tell => v.message = Some(format!("You have the latest version ({}).", name(self.current))),
            Err(e) if tell => v.message = Some(e),
            _ => {}
        }
    }

    fn check(&self) -> Result<Option<Found>, String> {
        let answer = (self.load)(LATEST, MAX_ANSWER)?;
        let found = newer(&answer, self.current)?;
        let mut v = self.view.lock().unwrap();
        if v.found != found {
            v.ready = false;
            v.found = found.clone();
        }
        v.failed = found.as_ref().is_some_and(|f| self.tries(f) >= MAX_TRIES);
        Ok(found)
    }

    /// Loads the setup, unless the right one is there already.
    fn prepare(&self, found: &Found) -> Result<(), String> {
        let (url, sha) = found.setup.as_ref().ok_or("This release has no setup that can be checked. Please use the download page.")?;
        let target = self.setup_path(found.version);
        let mut pending = Pending { version: name(found.version), sha256: sha.clone(), tries: self.tries(found) };
        if read_checked(&target, sha).is_none() {
            let data = (self.load)(url, MAX_SETUP)?;
            if sha256(&data).as_deref() != Some(sha) {
                // Counts too, or a broken release would be loaded again every few hours.
                pending.tries += 1;
                store::write_json(&self.pending_path(), &pending);
                return Err("The download is damaged and was not used. Please try again.".into());
            }
            for old in std::fs::read_dir(&self.folder).into_iter().flatten().flatten() {
                if old.file_name() != "pending.json" {
                    let _ = std::fs::remove_file(old.path());
                }
            }
            let tmp = target.with_extension("tmp");
            std::fs::create_dir_all(&self.folder)
                .and_then(|()| std::fs::write(&tmp, data))
                .and_then(|()| std::fs::rename(&tmp, &target))
                .map_err(|e| format!("The update could not be saved: {e}"))?;
        }
        if !store::write_json(&self.pending_path(), &pending) {
            return Err("The update could not be saved.".into());
        }
        self.view.lock().unwrap().ready = true;
        Ok(())
    }

    /// Starts the setup, which waits until this program has ended.
    fn install(&self, restart: bool, by_itself: bool) -> Result<(), String> {
        let failed = "The update could not be started. Please use the download page.";
        let mut pending = self.pending().ok_or(failed)?;
        let version = number(&pending.version).filter(|v| *v > self.current).ok_or(failed)?;
        if !self.installed || self.started.load(Ordering::Relaxed) || (by_itself && pending.tries >= MAX_TRIES) {
            return Err(failed.into());
        }
        let setup = self.setup_path(version);
        // Open until the setup runs, so that nothing can replace the checked file in between.
        let _file = read_checked(&setup, &pending.sha256).ok_or("The loaded update is damaged and was not used. Please try again.")?;
        // Counted first: if that fails, a broken update could be started again and again.
        pending.tries += 1;
        if !store::write_json(&self.pending_path(), &pending) {
            return Err(failed.into());
        }
        let mut args: Vec<String> = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"].map(String::from).into();
        args.push(format!("/WAITPID={}", std::process::id()));
        args.push(format!("/RELAUNCH={}", restart as u8));
        if !(self.run)(&setup, &args) {
            return Err(failed.into());
        }
        self.started.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Before the window of a start with Windows exists. If true, the setup starts the program again.
    pub fn at_start(&self, wanted: bool) -> bool {
        wanted && self.install(true, true).is_ok()
    }

    /// After the window is gone.
    pub fn at_exit(&self, wanted: bool) {
        if wanted
            && self.quit.load(Ordering::Relaxed)
            && !win::shutting_down()
            && let Ok(_work) = self.work.try_lock()
        {
            let _ = self.install(false, true);
        }
    }

    fn now(&self) -> Result<(), String> {
        let _work = self.work.lock().unwrap();
        let found = self.view().found.ok_or("Please check for updates first.")?;
        self.prepare(&found)?;
        self.install(true, false)
    }

    /// Removes a setup that did its work. False if it has to be tried again, because it still runs.
    fn tidy(&self) -> bool {
        let _work = self.work.lock().unwrap();
        if self.pending().is_none_or(|p| number(&p.version).is_some_and(|v| v > self.current)) {
            return true;
        }
        let _ = std::fs::remove_file(self.setup_path(number(&self.pending().unwrap().version).unwrap_or_default()));
        let left = std::fs::read_dir(&self.folder).into_iter().flatten().flatten().any(|f| f.path().extension().is_some_and(|e| e == "exe"));
        !left && std::fs::remove_dir_all(&self.folder).is_ok()
    }

    fn setup_path(&self, v: Version) -> PathBuf {
        self.folder.join(setup_name(v))
    }

    fn pending_path(&self) -> PathBuf {
        self.folder.join("pending.json")
    }

    fn pending(&self) -> Option<Pending> {
        store::read_json(&self.pending_path())
    }

    fn tries(&self, found: &Found) -> u32 {
        self.pending().filter(|p| number(&p.version) == Some(found.version)).map_or(0, |p| p.tries)
    }
}

fn setup_name(v: Version) -> String {
    format!("claude-everywhere-{}-setup.exe", name(v))
}

/// The newer version in the answer of GitHub, if there is one.
fn newer(answer: &[u8], current: Version) -> Result<Option<Found>, String> {
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        browser_download_url: String,
        digest: Option<String>,
    }
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        assets: Vec<Asset>,
    }
    let unreadable = "The answer from GitHub could not be read. Please try again later.";
    let release: Release = serde_json::from_slice(answer).map_err(|_| unreadable)?;
    let version = number(&release.tag_name).ok_or(unreadable)?;
    if version <= current {
        return Ok(None);
    }
    let setup = release.assets.into_iter().find(|a| a.name == setup_name(version)).and_then(|a| {
        let sha = a.digest?.strip_prefix("sha256:")?.to_ascii_lowercase();
        (sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then_some((a.browser_download_url, sha))
    });
    Ok(Some(Found { version, setup }))
}

/// In the background as long as the program runs. Only asks GitHub while the user wants that.
pub fn run(app: Arc<App>) {
    std::thread::sleep(FIRST);
    let mut tidy = false;
    loop {
        tidy = tidy || app.updates.tidy();
        let due = app.updates.looked.lock().unwrap().is_none_or(|t| t.elapsed() >= AGAIN);
        let wanted = app.state.lock().unwrap().cfg.auto_update;
        if due && wanted {
            app.updates.look(true, false);
            app.repaint();
        }
        // The option may be switched on at any time.
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// The user asks.
pub fn check(app: &Arc<App>) {
    let load = app.state.lock().unwrap().cfg.auto_update;
    {
        let mut v = app.updates.view.lock().unwrap();
        v.busy = true;
        v.message = Some("Looking for a new version ...".into());
    }
    let app = app.clone();
    std::thread::spawn(move || {
        app.updates.look(load, true);
        app.repaint();
    });
}

/// "Update now": loads and starts the setup, then ends the program.
pub fn now(app: &Arc<App>) {
    {
        let mut v = app.updates.view.lock().unwrap();
        v.busy = true;
        v.message = Some("Loading the update, the program then restarts hidden ...".into());
    }
    let app = app.clone();
    std::thread::spawn(move || {
        match app.updates.now() {
            // Stays busy, the program ends.
            Ok(()) => win::request_close(&app),
            Err(e) => {
                let mut v = app.updates.view.lock().unwrap();
                v.busy = false;
                v.message = Some(e);
            }
        }
        app.repaint();
    });
}

/// The open file if its content has this hash. While it is open, others can only read it.
fn read_checked(path: &Path, sha: &str) -> Option<std::fs::File> {
    let mut file = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(path).ok()?;
    let mut data = Vec::new();
    file.read_to_end(&mut data).ok()?;
    (sha256(&data)? == sha).then_some(file)
}

fn sha256(data: &[u8]) -> Option<String> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.is_ok().then(|| out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Host and path of an address, if it is one of GitHub.
fn github(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    let ours = ["github.com", "api.github.com"].contains(&host)
        || host.strip_suffix(".githubusercontent.com").is_some_and(|h| h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.'));
    (ours && path.bytes().all(|b| b.is_ascii_graphic())).then_some((host, path))
}

/// Loads an address of GitHub, also after redirects.
fn fetch(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let mut url = url.to_string();
    for _ in 0..5 {
        let (host, path) = github(&url).ok_or("GitHub sent an unexpected download address.")?;
        match get(host, path, limit)? {
            Answer::Data(data) => return Ok(data),
            Answer::Redirect(to) => url = to,
        }
    }
    Err("GitHub does not answer as expected. Please try again later.".into())
}

enum Answer {
    Data(Vec<u8>),
    Redirect(String),
}

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> windows::core::Result<Self> {
        if h.is_null() { Err(windows::core::Error::from_thread()) } else { Ok(Self(h)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn get(host: &str, path: &str, limit: usize) -> Result<Answer, String> {
    let offline = |_| "GitHub cannot be reached. Please check your internet connection.".to_string();
    let until = Instant::now() + Duration::from_secs(600);
    unsafe {
        let agent = w!("Claude-Everywhere");
        let session = Handle::new(WinHttpOpen(agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0)).map_err(offline)?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 30_000, 30_000).map_err(offline)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0)).map_err(offline)?;
        let request = WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        let request = Handle::new(request).map_err(offline)?;
        // Redirects are followed in `fetch`, which checks the address first.
        let off = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&off.to_ne_bytes())).map_err(offline)?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(offline)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(offline)?;

        let (mut status, mut size) = (0u32, 4u32);
        let query = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, query, PCWSTR::null(), Some(&mut status as *mut _ as _), &mut size, std::ptr::null_mut()).map_err(offline)?;
        if [301, 302, 303, 307, 308].contains(&status) {
            let mut to = vec![0u16; 8192];
            let mut size = to.len() as u32 * 2;
            WinHttpQueryHeaders(request.0, WINHTTP_QUERY_LOCATION, PCWSTR::null(), Some(to.as_mut_ptr() as _), &mut size, std::ptr::null_mut())
                .map_err(offline)?;
            return Ok(Answer::Redirect(String::from_utf16_lossy(&to[..size as usize / 2])));
        }
        if status != 200 {
            return Err(format!("GitHub does not answer as expected (error {status}). Please try again later."));
        }
        let mut data = Vec::new();
        let mut part = vec![0u8; 64 << 10];
        loop {
            let mut n = 0;
            WinHttpReadData(request.0, part.as_mut_ptr() as _, part.len() as u32, &mut n).map_err(offline)?;
            if n == 0 {
                return Ok(Answer::Data(data));
            }
            data.extend_from_slice(&part[..n as usize]);
            if data.len() > limit {
                return Err("The download is larger than expected.".into());
            }
            if Instant::now() > until {
                return Err("The download took too long. Please try again later.".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETUP: &[u8] = b"not really a setup";

    fn release(tag: &str, digest: &str) -> String {
        let name = format!("claude-everywhere-{}-setup.exe", tag.trim_start_matches('v'));
        serde_json::json!({ "tag_name": tag, "assets": [
            { "name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/x", "digest": null },
            { "name": name, "browser_download_url": "https://github.com/setup", "digest": digest },
        ]})
        .to_string()
    }

    fn good() -> String {
        format!("sha256:{}", sha256(SETUP).unwrap())
    }

    type Runs = Arc<Mutex<Vec<Vec<String>>>>;

    /// Version 1.2.3 with its own folder. Starts nothing, only notes what would be started.
    fn updater(test: &str, installed: bool, release: String) -> (Updater, Runs) {
        let folder = std::env::temp_dir().join(format!("claude-everywhere-update-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let runs = Runs::default();
        let r = runs.clone();
        let load = move |url: &str, _: usize| Ok(if url == LATEST { release.clone().into_bytes() } else { SETUP.to_vec() });
        let run = move |_: &Path, args: &[String]| {
            r.lock().unwrap().push(args.to_vec());
            true
        };
        (Updater::new(folder, installed, "1.2.3", Box::new(load), Box::new(run)), runs)
    }

    /// The same program after a restart.
    fn restarted(u: Updater, current: &str) -> Updater {
        Updater::new(u.folder, u.installed, current, u.load, u.run)
    }

    #[test]
    fn versions() {
        assert_eq!(number("v1.10.2"), Some([1, 10, 2]));
        assert!(number("1.10.0") > number("1.9.9"));
        for bad in ["", "1.2", "1.2.3.4", "1.2.3-beta", "1.+2.3", "1..3", "vv1.2.3", "1.2.99999999999"] {
            assert_eq!(number(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_newer_versions() {
        let found = |tag: &str| newer(release(tag, &good()).as_bytes(), [1, 2, 3]).unwrap().map(|f| f.version);
        assert_eq!(found("v1.2.3"), None);
        assert_eq!(found("v1.2.2"), None);
        assert_eq!(found("v1.10.0"), Some([1, 10, 0]));
        assert!(newer(b"<html>", [1, 2, 3]).is_err());
        for bad in ["", "sha256:", "sha256:12", "md5:0123", &"0".repeat(64)] {
            assert_eq!(newer(release("v2.0.0", bad).as_bytes(), [1, 2, 3]).unwrap().unwrap().setup, None, "{bad}");
        }
    }

    #[test]
    fn only_github() {
        assert_eq!(github("https://api.github.com/repos/x?y=1"), Some(("api.github.com", "/repos/x?y=1")));
        assert!(github("https://release-assets.githubusercontent.com/a").is_some());
        for bad in [
            "http://github.com/a",
            "https://github.com",
            "https://github.com.evil.example/a",
            "https://evilgithubusercontent.com/a",
            "https://user@github.com/a",
            "https://evil.example\\.githubusercontent.com/a",
            "https://evil.example?.githubusercontent.com/a",
            "https://github.com:8443/a",
            "https://github.com/a b",
            "/relative",
        ] {
            assert_eq!(github(bad), None, "{bad}");
        }
    }

    #[test]
    fn hash() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn installs_when_the_user_quits() {
        let (u, runs) = updater("quit", true, release("v1.3.0", &good()));
        u.look(true, false);
        assert!(u.view().ready);
        u.at_exit(true);
        assert!(runs.lock().unwrap().is_empty(), "closed by the uninstaller, not by the user");
        u.quit.store(true, Ordering::Relaxed);
        u.at_exit(false);
        assert!(runs.lock().unwrap().is_empty(), "switched off again");
        u.at_exit(true);
        let args = runs.lock().unwrap()[0].clone();
        assert!(args.contains(&"/VERYSILENT".into()) && args.contains(&"/RELAUNCH=0".into()));
        assert!(args.contains(&format!("/WAITPID={}", std::process::id())));
        std::fs::remove_dir_all(u.folder).unwrap();
    }

    #[test]
    fn gives_up_but_the_user_can_still_try() {
        let (mut u, runs) = updater("tries", true, release("v1.3.0", &good()));
        u.look(true, false);
        for _ in 0..MAX_TRIES {
            u = restarted(u, "1.2.3");
            assert!(u.at_start(true));
        }
        u = restarted(u, "1.2.3");
        assert!(!u.at_start(true));
        u.look(true, false);
        assert!(u.view().failed && !u.view().ready);
        assert_eq!(runs.lock().unwrap().len(), MAX_TRIES as usize);
        u.now().unwrap();
        assert!(runs.lock().unwrap().last().unwrap().contains(&"/RELAUNCH=1".into()));
        // The update worked.
        let u = restarted(u, "1.3.0");
        assert!(!u.at_start(true));
        assert!(u.tidy());
        assert!(!u.folder.exists());
    }

    #[test]
    fn refuses_a_wrong_or_changed_setup() {
        let (u, runs) = updater("wrong", true, release("v1.3.0", &format!("sha256:{}", "0".repeat(64))));
        u.look(true, true);
        assert!(!u.view().ready && u.view().message.unwrap().contains("damaged"));
        assert!(!u.at_start(true) && !u.setup_path([1, 3, 0]).exists());
        u.look(true, false);
        assert_eq!(u.tries(&u.view().found.unwrap()), MAX_TRIES, "not loaded again and again");
        std::fs::remove_dir_all(&u.folder).unwrap();

        let (u, _) = updater("missing", true, release("v1.3.0", ""));
        u.look(true, false);
        assert!(u.view().found.is_some() && u.now().is_err() && !u.folder.exists());

        let (u, changed) = updater("changed", true, release("v1.3.0", &good()));
        u.look(true, false);
        std::fs::write(u.setup_path([1, 3, 0]), "something else").unwrap();
        assert!(!u.at_start(true));
        assert!(runs.lock().unwrap().is_empty() && changed.lock().unwrap().is_empty());
        std::fs::remove_dir_all(u.folder).unwrap();
    }

    #[test]
    fn portable_version_only_tells() {
        let (u, runs) = updater("portable", false, release("v1.3.0", &good()));
        u.look(true, false);
        assert_eq!(u.view().found.unwrap().version, [1, 3, 0]);
        assert!(!u.folder.exists());
        assert!(u.install(true, false).is_err() && runs.lock().unwrap().is_empty());
    }

    #[test]
    fn offline_is_silent_unless_asked() {
        let (mut u, _) = updater("offline", true, String::new());
        u.load = Box::new(|_, _| Err("offline".into()));
        u.look(true, false);
        assert!(u.view().message.is_none() && !u.view().busy);
        u.look(false, true);
        assert_eq!(u.view().message.as_deref(), Some("offline"));
    }

    /// Needs the internet: `cargo test real_release -- --ignored`. Loads and checks the setup, but does not start it.
    #[test]
    #[ignore]
    fn real_release() {
        let (mut u, runs) = updater("real", true, String::new());
        u.load = Box::new(fetch);
        u.current = [0, 0, 1];
        u.look(true, true);
        let v = u.view();
        assert!(v.ready, "{:?}", v.message);
        assert!(runs.lock().unwrap().is_empty());
        std::fs::remove_dir_all(u.folder).unwrap();
        assert!(fetch("https://github.com/nicoflbr/Claude-Everywhere/no-such-page", 1 << 20).unwrap_err().contains("404"));
    }
}
