use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, MAX_PATH};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::PWSTR;

const OTHER: &str = "Otros";

static LAST: Mutex<Option<GameApp>> = Mutex::new(None);

#[derive(Clone)]
struct GameApp {
    name: String,
    exe: PathBuf,
}

const KNOWN: &[(&str, &str)] = &[
    ("valorant-win64-shipping", "Valorant"),
    ("rocketleague", "Rocket League"),
    ("rocketleague_eac", "Rocket League"),
    ("league of legends", "League of Legends"),
    ("tftclient-win64-shipping", "Teamfight Tactics"),
    ("tftclient", "Teamfight Tactics"),
    ("fortniteclient-win64-shipping", "Fortnite"),
    ("fortniteclient-win64-shipping_eac_eos", "Fortnite"),
    ("fortniteclient-win64-shipping_eac", "Fortnite"),
    ("fortniteclient-win64-shipping_be", "Fortnite"),
    ("cs2", "Counter-Strike 2"),
    ("csgo", "CS:GO"),
    ("deadlock", "Deadlock"),
    ("dota2", "Dota 2"),
    ("r5apex", "Apex Legends"),
    ("r5apex_dx12", "Apex Legends"),
    ("overwatch", "Overwatch 2"),
    ("cod", "Call of Duty"),
    ("cod24-cod", "Call of Duty"),
    ("modernwarfare", "Call of Duty"),
    ("blackopscoldwar", "Call of Duty"),
    ("blackops6", "Call of Duty"),
    ("rainbowsix", "Rainbow Six Siege"),
    ("rainbowsix_be", "Rainbow Six Siege"),
    ("tslgame", "PUBG"),
    ("escapefromtarkov", "Escape from Tarkov"),
    ("rustclient", "Rust"),
    ("destiny2", "Destiny 2"),
    ("warframe.x64", "Warframe"),
    ("warframe", "Warframe"),
    ("gta5", "GTA V"),
    ("gta5_enhanced", "GTA V"),
    ("rdr2", "Red Dead Redemption 2"),
    ("cyberpunk2077", "Cyberpunk 2077"),
    ("eldenring", "Elden Ring"),
    ("minecraft.windows", "Minecraft"),
    ("robloxplayerbeta", "Roblox"),
    ("genshinimpact", "Genshin Impact"),
    ("starrail", "Honkai Star Rail"),
    ("zenlesszonezero", "Zenless Zone Zero"),
    ("wow", "World of Warcraft"),
    ("wowclassic", "World of Warcraft"),
    ("hearthstone", "Hearthstone"),
    ("pathofexile", "Path of Exile"),
    ("pathofexile_x64", "Path of Exile"),
    ("pathofexilesteam", "Path of Exile"),
    ("lostark", "Lost Ark"),
    ("newworld", "New World"),
    ("helldivers2", "Helldivers 2"),
    ("palworld-win64-shipping", "Palworld"),
    ("bg3", "Baldur's Gate 3"),
    ("bg3_dx11", "Baldur's Gate 3"),
    ("hogwartslegacy", "Hogwarts Legacy"),
    ("starfield", "Starfield"),
    ("skyrimse", "Skyrim"),
    ("fallout4", "Fallout 4"),
    ("witcher3", "The Witcher 3"),
    ("monsterhunterworld", "Monster Hunter World"),
    ("monsterhunterwilds", "Monster Hunter Wilds"),
    ("darksoulsiii", "Dark Souls III"),
    ("sekiro", "Sekiro"),
    ("armoredcore6", "Armored Core VI"),
    ("bf2042", "Battlefield 2042"),
    ("bfv", "Battlefield V"),
    ("titanfall2", "Titanfall 2"),
    ("haloinfinite", "Halo Infinite"),
    ("sotgame", "Sea of Thieves"),
    ("fsd-win64-shipping", "Deep Rock Galactic"),
    ("lethal company", "Lethal Company"),
    ("phasmophobia", "Phasmophobia"),
    ("left4dead2", "Left 4 Dead 2"),
    ("payday3-win64-shipping", "Payday 3"),
    ("readyornot-win64-shipping", "Ready or Not"),
    ("huntgame", "Hunt: Showdown"),
    ("dayz_x64", "DayZ"),
    ("shootergame", "ARK"),
    ("arkascended", "ARK"),
    ("7daystodie", "7 Days to Die"),
    ("valheim", "Valheim"),
    ("sonsoftheforest", "Sons of the Forest"),
    ("theforest", "The Forest"),
    ("subnautica", "Subnautica"),
    ("nms", "No Man's Sky"),
    ("elitedangerous64", "Elite Dangerous"),
    ("star citizen", "Star Citizen"),
    ("starcitizen", "Star Citizen"),
    ("worldoftanks", "World of Tanks"),
    ("aces", "War Thunder"),
    ("worldofwarships", "World of Warships"),
    ("fc25", "EA Sports FC 25"),
    ("fc24", "EA Sports FC 24"),
    ("fc26", "EA Sports FC 26"),
    ("fifa23", "FIFA 23"),
    ("forzahorizon5", "Forza Horizon 5"),
    ("forzahorizon4", "Forza Horizon 4"),
    ("f1_24", "F1 24"),
    ("f1_25", "F1 25"),
    ("iracingsim64dx11", "iRacing"),
    ("acs", "Assetto Corsa"),
    ("eurotrucks2", "Euro Truck Simulator 2"),
    ("amtrucks", "American Truck Simulator"),
    ("streetfighter6", "Street Fighter 6"),
    ("tekken8", "Tekken 8"),
    ("mk12", "Mortal Kombat 1"),
    ("multiversus", "MultiVersus"),
    ("brawlhalla", "Brawlhalla"),
    ("fallguys_client", "Fall Guys"),
    ("among us", "Among Us"),
    ("terraria", "Terraria"),
    ("stardew valley", "Stardew Valley"),
    ("hades", "Hades"),
    ("hades2", "Hades II"),
    ("hollow_knight", "Hollow Knight"),
    ("silksong", "Silksong"),
    ("celeste", "Celeste"),
    ("deadcells", "Dead Cells"),
    ("risk of rain 2", "Risk of Rain 2"),
    ("ror2", "Risk of Rain 2"),
    ("deeprockgalactic", "Deep Rock Galactic"),
    ("thefinals", "The Finals"),
    ("discovery", "The Finals"),
    ("marvel-win64-shipping", "Marvel Rivals"),
    ("marvelrivals", "Marvel Rivals"),
    ("osu!", "osu!"),
    ("osu", "osu!"),
    ("geometrydash", "Geometry Dash"),
    ("rocketleague_eac_eos", "Rocket League"),
    ("tf2", "Team Fortress 2"),
    ("hl2", "Half-Life 2"),
    ("portal2", "Portal 2"),
    ("left4dead2", "Left 4 Dead 2"),
    ("insurgency", "Insurgency"),
    ("squadgame", "Squad"),
    ("hellletloose", "Hell Let Loose"),
    ("postscriptum", "Post Scriptum"),
    ("arma3_x64", "Arma 3"),
    ("arma3", "Arma 3"),
    ("reforger", "Arma Reforger"),
    ("dayz", "DayZ"),
    ("unturned", "Unturned"),
    ("rust", "Rust"),
    ("vrchat", "VRChat"),
    ("recroom", "Rec Room"),
    ("gorillatag", "Gorilla Tag"),
    ("beat saber", "Beat Saber"),
    ("beatsaber", "Beat Saber"),
];

const IGNORE: &[&str] = &[
    "raiderclips",
    "cliplocal",
    "explorer",
    "searchhost",
    "shellexperiencehost",
    "applicationframehost",
    "systemsettings",
    "textinputhost",
    "lockapp",
    "dwm",
    "steam",
    "steamwebhelper",
    "gameoverlayui",
    "epicgameslauncher",
    "epicwebhelper",
    "riotclientservices",
    "riotclientux",
    "riotclientuxrender",
    "valorant",
    "leagueclient",
    "leagueclientux",
    "leagueclientuxrender",
    "fortnitelauncher",
    "fortnitebootstrapper",
    "battle.net",
    "battle.net launcher",
    "eadesktop",
    "upc",
    "ubisoftconnect",
    "galaxyclient",
    "launcher",
    "minecraftlauncher",
    "robloxplayerinstaller",
    "chrome",
    "msedge",
    "firefox",
    "opera",
    "discord",
    "spotify",
    "code",
    "cursor",
    "devenv",
    "notepad",
    "taskmgr",
];

pub fn start_watch() {
    std::thread::spawn(|| loop {
        remember_foreground();
        std::thread::sleep(Duration::from_millis(400));
    });
}

pub fn clip_folder(base: &Path) -> PathBuf {
    remember_foreground();
    let game = LAST
        .lock()
        .unwrap()
        .clone()
        .unwrap_or(GameApp {
            name: OTHER.into(),
            exe: PathBuf::new(),
        });
    if !game.exe.as_os_str().is_empty() {
        remember_exe(&game.name, &game.exe);
    }
    let folder = base.join(&game.name);
    let _ = std::fs::create_dir_all(&folder);
    folder
}

pub fn clip_game(path: &Path, root: &Path) -> String {
    let Some(parent) = path.parent() else {
        return OTHER.into();
    };
    if parent == root {
        return OTHER.into();
    }
    parent
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| OTHER.into())
}

pub fn exe_for(game: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(map_path()).ok()?;
    for line in text.lines() {
        let (name, exe) = line.split_once('=')?;
        if name == game {
            let path = PathBuf::from(exe.trim());
            if path.exists() {
                return Some(path);
            }
        }
    }
    None
}

fn remember_foreground() {
    let Some(app) = foreground_app() else { return };
    if !app.exe.as_os_str().is_empty() {
        remember_exe(&app.name, &app.exe);
    }
    *LAST.lock().unwrap() = Some(app);
}

fn foreground_app() -> Option<GameApp> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let exe = process_path(pid)?;
        let stem = exe
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let key = stem.to_ascii_lowercase();
        if IGNORE.iter().any(|item| *item == key) {
            return None;
        }
        let name = KNOWN
            .iter()
            .find(|(exe_name, _)| *exe_name == key)
            .map(|(_, title)| (*title).to_string())
            .unwrap_or_else(|| pretty_name(&stem));
        Some(GameApp { name, exe })
    }
}

fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; MAX_PATH as usize];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

fn pretty_name(stem: &str) -> String {
    let cleaned = stem
        .trim_end_matches("-Win64-Shipping")
        .trim_end_matches("-Win64-Shipping_EAC")
        .replace(['_', '-'], " ");
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        OTHER.into()
    } else {
        cleaned.to_string()
    }
}

fn remember_exe(game: &str, exe: &Path) {
    let path = map_path();
    let current = format!("{game}={}", exe.display());
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    if existing.lines().any(|line| line == current) {
        return;
    }
    let mut lines: Vec<String> = existing
        .lines()
        .filter(|line| !line.starts_with(&format!("{game}=")))
        .map(str::to_string)
        .collect();
    lines.push(current);
    let _ = std::fs::write(path, lines.join("\n"));
}

fn map_path() -> PathBuf {
    crate::config::data_dir().join("games.txt")
}
