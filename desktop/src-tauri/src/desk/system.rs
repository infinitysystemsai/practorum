// What differs between the systems: the ids and lists of apps, and what is said about the system. Pure, so all of it is
// tested on every system.
//
// The id of an app, in any case. macOS: the bundle id. Windows: the package family name, else the program's file name
// ("notepad.exe", with or without the ending). Linux: the Flatpak or Snap id, else the program's file name. "" when none of
// these is known for sure.

use std::ffi::OsStr;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum System {
    Mac,
    Windows,
    X11,
    Wayland,
}

use System::{Mac, Wayland, Windows, X11};

impl System {
    pub fn here() -> System {
        if cfg!(target_os = "macos") {
            Mac
        } else if cfg!(windows) {
            Windows
        } else {
            let var = std::env::var_os;
            linux(var("WAYLAND_DISPLAY").as_deref(), var("XDG_SESSION_TYPE").as_deref())
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mac => "macOS",
            Windows => "Windows",
            X11 | Wayland => "Linux",
        }
    }

    /// "This …" in a text.
    pub fn computer(self) -> &'static str {
        if self == Mac { "Mac" } else { "computer" }
    }

    /// The keys an agent may press, as it is told.
    pub fn keys(self) -> &'static str {
        match self {
            Mac => "plain keys (no F keys), shift+key, cmd+c/v/x/z/shift+z/a/s/f/w/t/n/l/r, and arrows with cmd, alt or shift",
            _ => "plain keys (no F keys), shift+key, ctrl+c/v/x/z/shift+z/a/s/f/w/t/n/l/r, and arrows with ctrl or shift",
        }
    }

    /// The system refused `what`.
    pub fn not_allowed(self, what: &str) -> String {
        match self {
            Mac => format!("macOS does not allow Practorum this. Ask the user to allow {what} in System Settings."),
            _ => format!("{} does not allow Practorum this: {what}.", self.name()),
        }
    }

    /// What does not work here, for the user in the dialog of computer use, as the live tests measured it (Linux: the table
    /// "What works" of plan 2 of background mode, and its Task 1).
    pub fn limits(self) -> &'static [&'static str] {
        match self {
            Windows => &[
                "Apps that run as administrator: Windows does not let Practorum see or use them.",
                "Browsers and Electron apps, such as Edge and VS Code: the agent can set a field's text and press, but not type \
                 or press Return there; for that it needs your mouse.",
                "Some parts of apps answer only to your mouse, such as the menus of Notepad and the text in VS Code's editor.",
                "Windows asks no permission for this: an agent that runs without the sandbox can reach your apps past these \
                 questions.",
            ],
            X11 => &[
                "In the background the agent can press and set the text of fields in GTK and Qt apps and in Firefox, and scroll only \
                 in Firefox. Typing, keys and clicks at a point need your mouse.",
                "Some controls do not answer: check boxes in GTK 4 apps, and text fields of Firefox on Ubuntu 22.04.",
                CHROME,
                REOPEN,
                INTERPRETED,
                NO_PERMISSION,
            ],
            Wayland => &[
                "On Wayland the agent cannot use your mouse: it can press and set the text of fields in GTK and Qt apps, but not \
                 type, press keys, scroll or click at a point. It cannot press check boxes in GTK 4 apps.",
                "Pictures only of a window you choose with “Choose its window” beside the app. Without one the agent works with the \
                 names of buttons and fields.",
                "Firefox, Chrome and Electron apps were not tried on Wayland.",
                "On X11, Chrome, VS Code and other Electron apps show their controls only when they were started with \
                 --force-renderer-accessibility, and then the agent can only press.",
                REOPEN,
                "The keys that stop it from any app need GNOME 48 or later, or KDE. Elsewhere click Stop in the chat or in the tray.",
                INTERPRETED,
                NO_PERMISSION,
            ],
            Mac => &[],
        }
    }

    /// Why an agent does not get the mouse, where the driver has none for it.
    pub fn no_mouse(self) -> &'static str {
        match self {
            Wayland => "The mouse cannot be used here: on Wayland no app can see where it is, so the user could not stop you by moving it.",
            _ => "The mouse cannot be used here.",
        }
    }

    /// Where Return may send what was typed, and cmd+r or ctrl+r only loads the page again.
    pub fn browser(self, id: &str) -> bool {
        self.listed(match self {
            Mac => MAC_BROWSERS,
            Windows => WINDOWS_BROWSERS,
            X11 | Wayland => LINUX_BROWSERS,
        }, id)
    }

    /// Mail apps and messengers, where Return may send what was typed.
    pub fn messenger(self, id: &str) -> bool {
        match self {
            Mac => self.listed(MAC_MESSENGERS, id),
            _ => has_part(MESSENGERS, &self.plain(id)) || self.listed(MESSENGERS_WHOLE, id),
        }
    }

    /// Local editors where Return in a text field only adds a line or moves on. Code editors are not here on purpose: Return
    /// in their terminal runs a command.
    /// Lets Return go freely, so only the real one: a copy outside the system's folders (`notepad.exe#…`) is not it.
    pub fn editor(self, id: &str) -> bool {
        !(self == Windows && id.contains('#')) && self.listed(match self {
            Mac => MAC_EDITORS,
            Windows => WINDOWS_EDITORS,
            X11 | Wayland => LINUX_EDITORS,
        }, id)
    }

    /// Shows files, and the desktop. Only the real one: it gets every folder window, so a copy elsewhere (`explorer.exe#…`) is not it.
    pub fn files(self, id: &str) -> bool {
        !(self == Windows && id.contains('#')) && self.listed(match self {
            Mac => &["com.apple.finder"],
            Windows => &["explorer"],
            X11 | Wayland => LINUX_FILES,
        }, id)
    }

    fn plain(self, id: &str) -> String {
        let id = id.to_lowercase();
        // on Windows the id of a program outside the system's folders also says its folder (`code.exe#1a2b3c4d`): what kind of
        // app it is, is its file
        let file = if self == Windows { id.split('#').next().unwrap_or_default() } else { &id };
        if self == Windows { file.strip_suffix(".exe").unwrap_or(file).to_string() } else { id.clone() }
    }

    /// An entry ending in "." or "_" is the beginning of an id: a vendor, or a package of any publisher.
    fn listed(self, list: &[&str], id: &str) -> bool {
        let id = self.plain(id);
        list.iter().any(|e| id == *e || (e.ends_with(['.', '_']) && id.starts_with(e)))
    }
}

/// Wayland wins when both are there: X11 would show only old apps then.
fn linux(display: Option<&OsStr>, session: Option<&OsStr>) -> System {
    if display.is_some_and(|d| !d.is_empty()) || session.is_some_and(|s| s.eq_ignore_ascii_case("wayland")) { Wayland } else { X11 }
}

fn has_part(parts: &[&str], s: &str) -> bool {
    parts.iter().any(|p| s.contains(p))
}

const MAC_BROWSERS: &[&str] = &[
    "com.apple.safari", "com.google.chrome", "org.mozilla.firefox", "company.thebrowser.", "com.microsoft.edgemac",
    "com.brave.browser", "com.operasoftware.", "com.vivaldi.",
];
const WINDOWS_BROWSERS: &[&str] = &["msedge", "chrome", "chromium", "firefox", "mozilla.firefox_", "brave", "opera", "vivaldi", "arc",
    "thebrowsercompany.arc_", "librewolf", "waterfox", "zen", "iexplore", "microsoft.microsoftedge.", "microsoft.microsoftedge_"];
const LINUX_BROWSERS: &[&str] = &["firefox", "firefox-bin", "firefox-esr", "org.mozilla.firefox", "chrome", "google-chrome", "com.google.chrome",
    "chromium", "chromium-browser", "org.chromium.chromium", "msedge", "com.microsoft.edge", "brave", "brave-browser", "com.brave.browser",
    "opera", "com.opera.opera", "vivaldi", "vivaldi-bin", "com.vivaldi.vivaldi", "epiphany", "epiphany-browser", "org.gnome.epiphany",
    "falkon", "org.kde.falkon", "konqueror", "librewolf", "io.gitlab.librewolf-community", "zen", "app.zen_browser.zen"];

const MAC_MESSENGERS: &[&str] = &[
    "com.apple.mail", "com.microsoft.outlook", "com.readdle.smartemail", "com.apple.mobilesms", "com.tinyspeck.slackmacgap",
    "ru.keepcoder.telegram", "net.whatsapp.",
];
// Parts of ids on Windows and Linux, where one app has an id for each way to install it. More of them only ever ask more.
const MESSENGERS: &[&str] = &["mail", "outlook", "olk", "windowscommunicationsapps", "thunderbird", "evolution", "geary", "teams", "slack",
    "discord", "telegram", "whatsapp", "signal", "skype", "zoom", "element-desktop", "im.riot.", "fractal", "wechat", "weixin", "wecom", "viber",
    "messenger", "mattermost", "rocket", "zulip", "pidgin", "gajim", "dino", "hexchat", "konversation", "neochat", "nheko", "betterbird", "kontact",
    "kakaotalk", "naver.line", "dingtalk", "feishu", "threema", "beeper", "ferdium", "rambox", "webex", "lync", "vesktop", "trillian", "zalo"];
// Whole ids of the same, too short to look for inside others.
const MESSENGERS_WHOLE: &[&str] = &["element", "line", "wire", "com.wire.wiredesktop", "qq", "com.qq.qq", "lark", "session", "jami", "caprine", "icq"];

const MAC_EDITORS: &[&str] = &["com.apple.textedit", "com.apple.notes", "com.apple.iwork.", "com.microsoft.word", "com.microsoft.excel"];
// With the publisher's own part: a package of somebody else may have the same name.
const WINDOWS_EDITORS: &[&str] = &["notepad", "microsoft.windowsnotepad_8wekyb3d8bbwe", "wordpad", "winword", "excel", "soffice.bin"];
const LINUX_EDITORS: &[&str] = &["gnome-text-editor", "org.gnome.texteditor", "gedit", "org.gnome.gedit", "kwrite", "org.kde.kwrite",
    "mousepad", "org.xfce.mousepad", "xed", "pluma", "soffice.bin", "org.libreoffice.libreoffice"];

// With the programs that only draw the desktop.
const LINUX_FILES: &[&str] = &["nautilus", "org.gnome.nautilus", "dolphin", "org.kde.dolphin", "nemo", "nemo-desktop", "caja", "thunar",
    "pcmanfm", "pcmanfm-qt", "io.elementary.files", "xfdesktop", "plasmashell", "gnome-shell"];

// ---------- what an agent never uses ----------

// Parts of app names the agent never operates: they run commands, change the system or hold secrets.
const MAC_NEVER_NAMES: &[&str] = &["terminal", "iterm", "warp", "ghostty", "kitty", "alacritty", "wezterm", "system settings",
    "system preferences", "keychain", "password", "1password", "bitwarden", "lastpass", "dashlane", "keepass", "enpass",
    "securityagent", "coreautha", "loginwindow", "script editor", "automator", "practorum",
    // virtual machines and remote desktops: in them, the agent would reach a whole other system
    "virtualbox", "vmware", "parallels desktop", "anydesk", "teamviewer", "rustdesk"];
// Bundle ids, lower case. The first block is the same apps, with every Practorum build. The second is the windows macOS opens
// to ask the user something: Practorum's own questions are shown by them, so an agent must not answer them.
const MAC_NEVER_IDS: &[&str] = &["com.apple.terminal", "com.googlecode.iterm2", "dev.warp.", "com.mitchellh.ghostty",
    "net.kovidgoyal.kitty", "org.alacritty", "io.alacritty", "com.github.wez.wezterm", "com.apple.systempreferences",
    "com.apple.settings", "com.apple.keychainaccess", "com.apple.passwords", "com.1password.", "com.agilebits.",
    "com.bitwarden.", "com.lastpass.", "com.dashlane.", "org.keepassxc.", "com.keepassium.", "in.sinew.enpass",
    "com.apple.securityagent", "com.apple.coreauthui", "com.apple.loginwindow", "com.apple.scripteditor2",
    "com.apple.automator", "com.apple.shortcuts", "dev.practorum.", "org.virtualbox.app.", "com.vmware.", "com.parallels.",
    "com.utmapp.", "com.philandro.anydesk", "com.teamviewer.", "com.carriez.rustdesk",
    "com.apple.usernotificationcenter", "com.apple.notificationcenterui", "com.apple.accessibility.",
    "com.apple.accessibilityuiserver", "com.apple.localauthentication.", "com.apple.localauthenticationremoteservice",
    "com.apple.coreservices.uiagent",
    "com.apple.tcc.authorizationpromptservice", "com.apple.installer", "com.apple.installer-progress",
    "com.apple.packageuikit.install-in-progress", "com.apple.authkit.authkitheadlessuihelper"];

// On Windows and Linux: parts of a name or an id ...
const SECRETS: &[&str] = &["password", "bitwarden", "lastpass", "dashlane", "keepass", "enpass", "nordpass", "protonpass", "proton pass",
    "proton.pass", "proton-pass", "roboform", "keeweb", "qtpass", "secrets", "buttercup", "passbolt", "padloc", "kleopatra", "authenticator", "authy",
    "practorum"];
const WINDOWS_NEVER_PARTS: &[&str] = &["terminal", "command prompt", "powershell", "alacritty", "wezterm", "ghostty", "conemu", "autohotkey",
    "power automate", "powerautomate", "remote desktop", "settings", "control panel", "task manager", "registry editor",
    "windows security", "sechealth", "securityhealth", "smartscreen", "credential", "experiencehost",
    // Linux distributions for WSL, as packages and as the programs that start them
    "ubuntu", "debian", "opensuse", "suselinux", "sles-", "kalilinux", "fedora", "archlinux", "archwsl", "alpinewsl", "almalinux", "oraclelinux", "rockylinux",
    "pengwin", "whitewaterfoundry", "anydesk", "teamviewer", "rustdesk",
    // virtual machines
    "virtualbox", "vmware", "hyper-v"];
// ... and whole ones. The second block is what starts programs or asks the user something; the frame of a Store app is not
// the app itself.
const WINDOWS_NEVER: &[&str] = &["cmd", "pwsh", "wt", "conhost", "openconsole", "wsl", "wslg", "wslhost", "canonicalgrouplimited.", "kali", "arch", "alpine",
    "ssh", "telnet", "plink", "nu", "nushell", "far", "far manager", "xonsh", "rio", "contour", "wave", "waveterm", "mintty", "git-bash", "git-cmd", "putty", "kitty", "hyper", "tabby", "warp", "mobaxterm", "msrdc", "msrdcw", "mstsc",
    "windows.immersivecontrolpanel_", "control", "mmc", "regedit", "regedt32", "taskmgr", "msconfig",
    "msiexec", "appinstaller", "microsoft.desktopappinstaller_", "consent", "creddialoghost", "microsoft.creddialoghost_", "logonui", "lockapp",
    "microsoft.lockapp_", "microsoft.aad.brokerplugin_", "microsoft.accountscontrol_", "microsoft.windows.apprep.chxapp_",
    "wscript", "cscript", "mshta", "rundll32", "regsvr32", "pad.", "searchhost", "searchapp", "searchui",
    "microsoft.windows.search_", "microsoftwindows.client.cbs_", "powertoys.", "applicationframehost", "vmconnect", "vmplayer"];
const LINUX_NEVER_PARTS: &[&str] = &["terminal", "terminator", "terminology", "konsole", "xterm", "cool-retro-term", "rxvt", "kitty", "rioterm", "ptyxis", "tilix", "guake", "yakuake", "alacritty",
    "wezterm", "ghostty", "settings", "control-center", "control center", "dconf", "seahorse", "keyring", "kwallet",
    "pinentry", "askpass", "gcr-prompter", "polkit", "policykit", "xdg-desktop-portal", "gnome-shell", "kwin", "plasmashell", "kcmshell",
    "gnome-software", "org.gnome.software", "plasma-discover", "org.kde.discover", "snap-store", "software-center", "software center",
    "ubuntu software", "appcenter", "app center", "pamac", "mintinstall", "synaptic", "packagekit", "gdebi", "software-properties",
    // the kinds of the Windows lists: remote shells and desktops, virtual machines, disks, the task manager, automation
    "putty", "remmina", "freerdp", "vncviewer", "remote desktop", "gnome-connections", "org.gnome.connections", "virt-viewer", "remote-viewer",
    "virt-manager", "virtual machine", "gnome-boxes", "org.gnome.boxes", "virtualbox", "vmware", "qemu-system", "gparted", "gnome-disks",
    "diskutility", "partitionmanager", "partition manager", "system-monitor", "systemmonitor", "system monitor", "ksysguard", "autokey",
    "taskmanager", "task manager", "lxtask", "missioncenter", "mission center", "nokyan.resources",
    "anydesk", "teamviewer", "rustdesk", "nxplayer", "nomachine", "x2go", "parsec", "moonlight"];
const LINUX_NEVER: &[&str] = &["console", "org.gnome.console", "kgx", "foot", "footclient", "org.codeberg.dnkl.foot", "st", "stterm", "hyper", "tabby", "org.tabby.tabby", "tilda", "termite", "zutty", "nu", "warp", "dev.warp.",
    "com.raggesilver.blackbox", "blackbox", "contour", "rio", "sakura", "software", "discover", "krunner", "rofi", "wofi", "dmenu", "ulauncher",
    "ssh", "telnet", "plink", "pterm", "krdc", "org.kde.krdc", "vinagre", "connections", "boxes", "disks", "qps", "resources", "apploader", "vmplayer"];
// Programs that run other programs: one yes would count for all of these. Some have a version in the name.
const INTERPRETERS: &[&str] = &["python", "java", "wine", "luajit", "autoit3", "mono-"];

// lines of `limits` on both kinds of Linux desktop
const CHROME: &str = "Chrome, VS Code and other Electron apps show their controls only when they were started with \
    --force-renderer-accessibility, and then the agent can only press. To use them, close them and start them that way.";
const REOPEN: &str = "A Qt app that was open before you turned this on may show no controls: close it and open it again.";
const INTERPRETED: &str = "Apps run by an interpreter, such as Python scripts, are never used: their id would count for every program \
    of that interpreter.";
const NO_PERMISSION: &str = "Linux asks no permission for this: an agent that runs without the sandbox can reach your apps past these \
    questions.";
const VERSIONED: &[&str] = &["pypy", "py", "pyw", "node", "nodejs", "bun", "deno", "electron", "gjs", "gjs-console", "perl", "wperl", "ruby", "rubyw", "php", "lua",
    "tclsh", "wish", "mono", "dotnet", "qml", "qmlscene", "sh", "bash", "dash", "zsh", "fish", "busybox", "env", "flatpak", "snap", "bwrap", "xdg-dbus-proxy"];

/// No file name of a program that runs as it is there: a path, one that was replaced while it ran, and a short name of
/// Windows ("PROGRA~1.EXE"), which hides the real one.
fn no_name(id: &str) -> bool {
    let short = || id.split('~').skip(1).any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    id.is_empty() || id.contains(['/', '\\']) || id.ends_with(" (deleted)") || short()
}

pub fn interpreter(id: &str) -> bool {
    let name = id.trim_end_matches(|c: char| c.is_ascii_digit() || ".-".contains(c));
    INTERPRETERS.iter().any(|i| id.starts_with(i)) || VERSIONED.contains(&name)
}

/// The bundle ids of programs on macOS that run other programs.
const MAC_INTERPRETERS: &[&str] = &["org.python.", "com.apple.python3", "com.github.electron", "net.java.", "com.oracle.java."];

/// The id of a program that runs other programs, on any system: it does not tell which app this is.
pub fn interpreters_id(id: &str) -> bool {
    let id = id.trim();
    Mac.listed(MAC_INTERPRETERS, id) || interpreter(&Windows.plain(id))
}

/// No id that the app list could be matched by. On macOS a bundle id is never an interpreter or a path.
fn no_id(sys: System, id: &str) -> bool {
    if sys == Mac {
        return id.is_empty();
    }
    let plain = sys.plain(id.trim());
    no_name(&plain) || interpreter(&plain)
}

/// An app the agent never uses: by its shown name or its id. An app with no id is refused, since the app list is matched by id
/// and nothing else could vouch for it.
pub fn never(sys: System, name: &str, id: &str) -> bool {
    no_id(sys, id) || never_named(sys, name, id)
}

/// The same for the app that a run built (own.rs), which may have no id: what its name or its id says holds for it too.
pub fn never_named(sys: System, name: &str, id: &str) -> bool {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let (parts, whole) = match sys {
        Mac => {
            let name = name.strip_suffix(".app").unwrap_or(&name);
            return sys.listed(MAC_NEVER_IDS, id) || has_part(MAC_NEVER_NAMES, name);
        }
        Windows => (WINDOWS_NEVER_PARTS, WINDOWS_NEVER),
        X11 | Wayland => (LINUX_NEVER_PARTS, LINUX_NEVER),
    };
    // "…term" is what most terminals are called: xterm, mlterm, waveterm, cosmic-term
    [name.as_str(), &sys.plain(id.trim())].iter().any(|s| s.ends_with("term") || has_part(SECRETS, s) || has_part(parts, s) || sys.listed(whole, s))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINUX: [System; 2] = [X11, Wayland];

    #[test]
    fn wayland_wins_when_both_are_there() {
        let is = |d: Option<&str>, s: Option<&str>| linux(d.map(OsStr::new), s.map(OsStr::new));
        for (d, s) in [(Some("wayland-0"), Some("x11")), (Some("wayland-0"), None), (None, Some("wayland")), (None, Some("Wayland"))] {
            assert_eq!(is(d, s), Wayland, "{d:?} {s:?}");
        }
        for (d, s) in [(None, None), (Some(""), None), (None, Some("x11")), (Some(""), Some("tty"))] {
            assert_eq!(is(d, s), X11, "{d:?} {s:?}");
        }
    }

    #[test]
    fn the_mac_list_has_names_ids_prefixes_and_the_windows_that_ask_the_user() {
        let never = |name: &str, id: &str| never(Mac, name, id);
        for (name, id) in [
            ("Terminal", "x.y"), ("iTerm2", "x.y"), ("x", "com.apple.Terminal"), ("x", "dev.warp.Warp-Stable"),
            ("x", "com.1password.1password"), ("1Password 7", "x.y"), ("Practorum", "x.y"),
            ("x", "dev.practorum.desktop"), ("x", "dev.practorum.desktop.dev"), ("x", "dev.practorum.beta"),
            ("x", "com.apple.UserNotificationCenter"), ("x", "com.apple.notificationcenterui"),
            ("x", "com.apple.accessibility.universalAccessAuthWarn"), ("x", "com.apple.LocalAuthentication.UIAgent"),
            ("x", "com.apple.LocalAuthenticationRemoteService"),
            ("x", "com.apple.coreservices.uiagent"), ("x", "com.apple.tcc.AuthorizationPromptService"),
            ("x", "com.apple.installer"), ("x", "com.apple.Installer-Progress"),
            ("x", "com.apple.authkit.AuthKitHeadlessUIHelper"), ("x", ""), ("Script Editor", "com.apple.ScriptEditor2"),
            ("x", "org.virtualbox.app.VirtualBoxVM"), ("VirtualBox", "x.y"), ("x", "com.vmware.fusion"), ("VMware Fusion", "x.y"),
            ("x", "com.parallels.desktop.console"), ("Parallels Desktop", "x.y"), ("x", "com.utmapp.UTM"), ("x", "com.teamviewer.TeamViewer"),
            ("AnyDesk", "x.y"), ("x", "com.carriez.rustdesk"),
        ] {
            assert!(never(name, id), "{name} {id}");
        }
        for (name, id) in [("Notes", "com.apple.Notes"), ("Safari", "com.apple.Safari"), ("x", "com.apple.accessibilityfoo"),
                           ("x", "dev.practorumx.app"), ("Textual", "com.codeux.textual")] {
            assert!(!never(name, id), "{name} {id}");
        }
    }

    #[test]
    fn windows_never_gives_a_terminal_the_settings_or_a_question_of_the_system() {
        for id in [
            "WindowsTerminal.exe", "wt.exe", "Microsoft.WindowsTerminal_8wekyb3d8bbwe", "Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe",
            "cmd.exe", "CMD", "powershell.exe", "powershell_ise.exe", "pwsh.exe", "Microsoft.PowerShell_8wekyb3d8bbwe", "conhost.exe", "OpenConsole.exe",
            "wsl.exe", "CanonicalGroupLimited.Ubuntu_79rhkp1fndgsc", "msrdc.exe", "mstsc.exe", "SystemSettings.exe",
            "windows.immersivecontrolpanel_cw5n1h2txyewy", "control.exe", "mmc.exe", "regedit.exe", "Taskmgr.exe", "msiexec.exe", "consent.exe",
            "CredentialUIBroker.exe", "LogonUI.exe", "LockApp.exe", "Microsoft.LockApp_cw5n1h2txyewy", "SecurityHealthSystray.exe",
            "Microsoft.SecHealthUI_8wekyb3d8bbwe", "smartscreen.exe", "wscript.exe", "cscript.exe", "mshta.exe", "rundll32.exe",
            "AutoHotkey64.exe", "PAD.Console.Host.exe", "Microsoft.PowerAutomateDesktop_8wekyb3d8bbwe", "1Password.exe", "KeePassXC.exe",
            "8bitSolutionsLLC.bitwardendesktop_h4e712dmw3xyy", "practorum.exe", "StartMenuExperienceHost.exe", "SearchHost.exe", "ApplicationFrameHost.exe",
            "TheDebianProject.DebianGNULinux_76v4gfsz19hv4", "debian.exe", "46932SUSE.openSUSETumbleweed_022rs5jcyhyac", "opensuse-leap-15.6.exe", "SLES-15-SP6.exe",
            "KaliLinux.54290C8133FEE_ey8k8hqnwqnmg", "kali.exe", "Somebody.Ubuntu24_abc", "ubuntu2204.exe", "fedoraremix.exe", "FedoraLinux-42.exe", "Arch.exe", "archlinux.exe",
            "WhitewaterFoundryLtd.Co.16571368D6CFF_kd1vv0z0vy70w", "ssh.exe", "nu.exe", "Far.exe", "mlterm.exe", "rio.exe", "contour.exe", "Wave.exe", "waveterm.exe",
        ] {
            assert!(never(Windows, "x", id), "{id}");
        }
        for name in ["Terminal", "Windows PowerShell", "Command Prompt", "Settings", "Control Panel", "Task Manager", "Registry Editor",
                     "Windows Security", "Power Automate", "Remote Desktop Connection", "cmd", "1Password", "Practorum", "Oracle VM VirtualBox", "VMware Workstation", "Hyper-V Manager"] {
            assert!(never(Windows, name, "x.exe") && never(Windows, name, name), "{name}");
        }
        for (name, id) in [("Notepad", "notepad.exe"), ("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe"), ("File Explorer", "explorer.exe"),
                           ("Microsoft Edge", "msedge.exe"), ("Visual Studio Code", "Code.exe"), ("Excel", "EXCEL.EXE"), ("Photos", "Microsoft.Windows.Photos_8wekyb3d8bbwe")] {
            assert!(!never(Windows, name, id) && !never(Windows, name, name), "{name} {id}");
        }
    }

    #[test]
    fn each_kind_that_windows_never_gives_linux_never_gives_either() {
        for (kind, windows, linux) in [
            ("remote shell", &["ssh.exe", "putty.exe", "plink.exe", "telnet.exe"][..], &["ssh", "putty", "pterm", "plink", "telnet"][..]),
            ("remote desktop", &["mstsc.exe", "msrdc.exe", "AnyDesk.exe", "TeamViewer.exe", "rustdesk.exe"], &["anydesk", "com.anydesk.Anydesk", "teamviewer",
                "com.teamviewer.TeamViewer", "rustdesk", "com.rustdesk.RustDesk", "nxplayer.bin", "x2goclient", "parsecd", "com.parsecgaming.parsec", "moonlight",
                "com.moonlight_stream.Moonlight", "remmina", "org.remmina.Remmina", "krdc", "org.kde.krdc", "vinagre", "gnome-connections",
                "org.gnome.Connections", "xfreerdp", "wlfreerdp", "sdl-freerdp", "sdl-freerdp3", "xtigervncviewer", "remote-viewer", "virt-viewer"]),
            ("virtual machine", &["CanonicalGroupLimited.Ubuntu_79rhkp1fndgsc", "wsl.exe", "VirtualBox.exe", "VirtualBoxVM.exe", "vmware.exe", "vmplayer.exe", "vmconnect.exe"], &["virt-manager", "gnome-boxes", "org.gnome.Boxes",
                "VirtualBox", "VirtualBoxVM", "vmware", "vmplayer-vmware", "vmplayer", "appLoader", "qemu-system-x86_64"]),
            ("system", &["regedit.exe", "control.exe", "mmc.exe", "msconfig.exe"], &["gparted", "gparted-pkexec", "gnome-disks", "org.gnome.DiskUtility",
                "partitionmanager", "org.kde.partitionmanager", "dconf-editor", "gnome-control-center"]),
            ("task manager", &["Taskmgr.exe"], &["gnome-system-monitor", "org.gnome.SystemMonitor", "plasma-systemmonitor", "ksysguard", "xfce4-taskmanager", "lxtask",
                "qps", "missioncenter", "io.missioncenter.MissionCenter", "net.nokyan.Resources", "resources"]),
            ("automation", &["AutoHotkey64.exe", "Microsoft.PowerAutomateDesktop_8wekyb3d8bbwe"], &["autokey-gtk", "autokey-qt"]),
            ("installer", &["msiexec.exe", "appinstaller.exe"], &["gdebi-gtk", "gnome-software", "plasma-discover"]),
            ("credential question", &["CredentialUIBroker.exe", "consent.exe"], &["pinentry-gnome3", "ssh-askpass", "gcr-prompter", "polkit-gnome-authentication-agent-1"]),
            ("launcher", &["SearchHost.exe"], &["krunner", "rofi", "ulauncher"]),
        ] {
            assert!(windows.iter().all(|id| never(Windows, "x", id)), "{kind} on Windows");
            for id in linux {
                assert!(LINUX.iter().all(|s| never(*s, "x", id)), "{kind}: {id}");
            }
        }
        for name in ["Remote Desktop Viewer", "Connections", "Boxes", "Virtual Machine Manager", "Disks", "GParted", "KDE Partition Manager", "System Monitor", "Remmina", "Task Manager", "Mission Center", "NoMachine"] {
            assert!(LINUX.iter().all(|s| never(*s, name, "x")), "{name}");
        }
    }

    #[test]
    fn linux_never_gives_a_terminal_the_settings_or_a_question_of_the_system() {
        for id in [
            "gnome-terminal-server", "kgx", "org.gnome.Console", "ptyxis", "org.gnome.Ptyxis", "konsole", "org.kde.konsole", "xterm", "xterm-256color", "cool-retro-term-bin", "tilix", "com.gexperts.Tilix",
            "terminator", "guake", "yakuake", "gnome-control-center", "org.gnome.Settings", "systemsettings", "systemsettings5", "seahorse", "kwalletmanager5",
            "kwalletd6", "polkit-gnome-authentication-agent-1", "polkit-kde-authentication-agent-1", "xdg-desktop-portal-gnome", "xdg-desktop-portal-gtk",
            "gnome-shell", "kwin_wayland", "kwin_x11", "plasmashell", "dconf-editor", "ca.desrt.dconf-editor", "gnome-software", "plasma-discover", "snap-store",
            "keepassxc", "org.keepassxc.KeePassXC", "1password", "com.bitwarden.desktop", "practorum", "krunner", "bash",
            "cosmic-term", "com.system76.CosmicTerm", "tilda", "termite", "mlterm", "waveterm", "dev.commandline.waveterm", "foot", "org.wezfurlong.wezterm", "Alacritty",
            "org.alacritty.Alacritty", "kitty", "net.kovidgoyal.kitty", "hyper", "tabby", "dev.warp.Warp", "warp-terminal", "com.mitchellh.ghostty", "rio", "com.rioterm.Rio", "st", "urxvt",
            "lxterminal", "mate-terminal", "xfce4-terminal", "com.raggesilver.BlackBox", "contour", "cool-retro-term", "kcmshell5", "kcmshell6",
            "org.gnome.World.Secrets", "gnome-secrets", "qtpass", "org.qtpass.QtPass", "keeweb", "app.keeweb.KeeWeb", "me.proton.Pass", "com.belmoussaoui.Authenticator",
        ] {
            assert!(LINUX.iter().all(|s| never(*s, "x", id)), "{id}");
        }
        for name in ["Terminal", "Console", "Konsole", "System Settings", "Software", "Discover", "App Center", "Passwords and Keys", "KWalletManager"] {
            assert!(LINUX.iter().all(|s| never(*s, name, "x")), "{name}");
        }
        for (name, id) in [("Text Editor", "gnome-text-editor"), ("Text Editor", "org.gnome.TextEditor"), ("Files", "nautilus"), ("Files", "org.gnome.Nautilus"),
                           ("Firefox", "firefox"), ("Firefox", "org.mozilla.firefox"), ("Visual Studio Code", "code"), ("Warpinator", "org.x.Warpinator")] {
            assert!(LINUX.iter().all(|s| !never(*s, name, id) && !never(*s, name, name)), "{name} {id}");
        }
    }

    #[test]
    fn an_interpreter_a_path_and_nothing_are_no_id() {
        for id in ["", " ", "python3.12", "python", "pythonw", "java", "javaw", "node", "node-22", "electron", "electron28", "gjs", "gjs-console", "perl5.36.0", "ruby3.2", "wine64-preloader",
                   "mono", "mono-sgen", "mono-sgen64", "luajit", "luajit-2.1.0-beta3", "gedit (deleted)", "PROGRA~1.EXE", "editor~2",
                   r"\\wsl.localhost\Ubuntu\usr\bin\gedit", r"\\server\share\app.exe", r"C:\Tools\app.exe", "/usr/bin/gedit"] {
            for sys in [Windows, X11, Wayland] {
                assert!(never(sys, "Editor", id), "{sys:?} {id}");
            }
        }
        for id in ["python.exe", "pythonw3.12.exe", "JAVAW.EXE", "node.exe", "electron.exe", "AutoIt3_x64.exe", "mono.exe", "PythonSoftwareFoundation.Python.3.12_qbz5n2kfra8p0"] {
            assert!(never(Windows, "Editor", id), "{id}");
        }
        assert!(!never(X11, "x", "shotwell") && !never(X11, "x", "electronmail") && !never(X11, "x", "pyrenamer") && !never(X11, "x", "monosnap") && !never(X11, "x", "notes~") && !never(X11, "x", "beekeeper-studio"), "a name that only starts like one");
    }

    #[test]
    fn an_app_without_an_id_is_never_used_unless_a_run_built_it_and_the_names_hold_for_that_too() {
        for sys in [Mac, Windows, X11, Wayland] {
            assert!(never(sys, "My app", "") && !never_named(sys, "My app", ""), "{sys:?}");
            assert!(never_named(sys, "Practorum", "") && never_named(sys, "1Password", ""), "{sys:?}");
        }
        assert!(never_named(Mac, "x", "dev.practorum.desktop.dev") && never_named(Mac, "x", "com.apple.Terminal") && !never_named(Mac, "Python", "org.python.python"));
        assert!(!never_named(Windows, "My app", "python.exe") && never_named(Windows, "x", "cmd.exe"));
        for id in ["org.python.python", "com.apple.python3", "com.github.Electron", "net.java.openjdk.java", "python3.13", "pythonw.exe", "electron.exe", "node"] {
            assert!(interpreters_id(id), "{id}");
        }
        for id in ["", "com.example.app", "com.github.electronics", "notes.exe"] {
            assert!(!interpreters_id(id), "{id}");
        }
    }

    #[test]
    fn each_system_knows_its_browsers_messengers_editors_and_files() {
        let all = |f: fn(System, &str) -> bool, sys: System, ids: &[&str]| ids.iter().for_each(|id| assert!(f(sys, id), "{sys:?} {id}"));
        all(System::browser, Mac, &["com.apple.Safari", "com.google.Chrome", "org.mozilla.firefox", "com.microsoft.edgemac"]);
        all(System::browser, Windows, &["msedge.exe", "chrome.exe", "Firefox.exe", "Mozilla.Firefox_n80bbvh6b1yt2", "Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe"]);
        all(System::messenger, Mac, &["com.apple.mail", "com.microsoft.Outlook", "com.tinyspeck.slackmacgap"]);
        all(System::messenger, Windows, &["OUTLOOK.EXE", "olk.exe", "Microsoft.OutlookForWindows_8wekyb3d8bbwe", "ms-teams.exe", "MSTeams_8wekyb3d8bbwe",
            "slack.exe", "thunderbird.exe", "microsoft.windowscommunicationsapps_8wekyb3d8bbwe", "Discord.exe",
            "Element.exe", "LINE.exe", "NAVER.LINEwin8_8ptj331gd3tyt", "KakaoTalk.exe", "betterbird.exe", "Zoom.exe", "WeChat.exe"]);
        all(System::editor, Windows, &["notepad.exe", "Microsoft.WindowsNotepad_8wekyb3d8bbwe", "WINWORD.EXE"]);
        all(System::files, Windows, &["explorer.exe", "Explorer.EXE"]);
        for sys in LINUX {
            all(System::browser, sys, &["firefox", "org.mozilla.firefox", "chrome", "com.google.Chrome", "msedge", "com.microsoft.Edge"]);
            all(System::messenger, sys, &["thunderbird", "org.mozilla.Thunderbird", "slack", "com.slack.Slack", "teams-for-linux", "org.gnome.Evolution", "org.telegram.desktop",
                "element-desktop", "im.riot.Riot", "kontact", "org.kde.kontact", "eu.betterbird.Betterbird"]);
            all(System::editor, sys, &["gnome-text-editor", "org.gnome.TextEditor", "gedit"]);
            all(System::files, sys, &["nautilus", "org.gnome.Nautilus", "dolphin"]);
        }
        assert!(!Windows.editor("Microsoft.WindowsNotepad_somebodyelse") && !Windows.editor("code.exe") && !X11.editor("code"));
        assert!(!Windows.browser("notepad.exe") && !Windows.messenger("notepad.exe") && !X11.files("firefox"));
        // a copy outside the system's folders still counts as a browser where that adds care, but never as an editor or File Explorer
        assert!(Windows.browser("msedge.exe#1a2b3c4d") && !Windows.editor("notepad.exe#1a2b3c4d") && !Windows.files("explorer.exe#1a2b3c4d"));
        assert!(!X11.messenger("inkscape-outline") && !X11.messenger("io.elementary.code"));
    }

    #[test]
    fn no_text_for_windows_or_linux_speaks_of_a_mac() {
        for sys in [Windows, X11, Wayland] {
            let limits = sys.limits().iter().map(|l| l.to_string());
            for t in [sys.name().to_string(), format!("this {}", sys.computer()), sys.keys().into(), sys.not_allowed("to read it"), sys.no_mouse().into()].into_iter().chain(limits) {
                assert!(["mac", "cmd", "system settings"].iter().all(|w| !t.to_lowercase().contains(w)), "{sys:?}: {t}");
            }
        }
    }

    #[test]
    fn the_dialog_says_what_does_not_work_on_windows_as_measured() {
        let all = Windows.limits().join(" ");
        for said in ["as administrator", "Electron", "set a field's text", "your mouse", "Notepad", "without the sandbox"] {
            assert!(all.contains(said), "{said}: {all}");
        }
        assert!(Windows.limits().iter().all(|l| l.ends_with('.') && l.len() < 300), "{all}");
        assert!(Mac.limits().is_empty(), "the Mac's dialog stays as it is");
    }

    #[test]
    fn the_dialog_says_what_works_on_x11_and_on_wayland_as_measured() {
        let (x11, wayland) = (X11.limits().join(" "), Wayland.limits().join(" "));
        for both in ["press and set the text of fields in GTK and Qt apps", "--force-renderer-accessibility", "can only press",
            "close it and open it again", "interpreter", "without the sandbox", "check boxes in GTK 4"] {
            assert!(x11.contains(both) && wayland.contains(both), "{both}:\n{x11}\n{wayland}");
        }
        for x in ["and in Firefox", "scroll only in Firefox", "need your mouse", "Firefox on Ubuntu 22.04"] {
            assert!(x11.contains(x) && !wayland.contains(x), "{x}");
        }
        for w in ["cannot use your mouse", "Choose its window", "GNOME 48 or later, or KDE", "Firefox, Chrome and Electron apps were not tried"] {
            assert!(wayland.contains(w) && !x11.contains(w), "{w}");
        }
        assert!([X11, Wayland].iter().flat_map(|s| s.limits()).all(|l| l.ends_with('.') && l.len() < 300), "{x11}\n{wayland}");
        // what was seen of Chrome on X11 is not said of Wayland, where nobody tried it
        assert!(Wayland.limits().iter().filter(|l| l.contains("Chrome")).all(|l| l.starts_with("On X11, ") || l.contains("not tried")), "{wayland}");
    }
}
