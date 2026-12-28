//! Game discovery. Each source has a pure parser plus a directory walker. The
//! walkers take the home directory as an argument so tests can use fixtures.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use rt_core::{Error, Result};

use crate::vdf::{self, Node};
use crate::{Game, Kind, Source};

pub const WAR_THUNDER_APPID: u32 = 236390;

/// Discovers games under `home` (Steam, Lutris, Heroic, native War Thunder).
/// Unreadable or malformed entries are skipped.
pub fn discover(home: &Path) -> Result<Vec<Game>> {
    let steam = steam_games(home);
    let mut games = Vec::new();
    let native_wt = native_war_thunder(home, &steam);
    games.extend(steam);
    games.extend(lutris_games(home));
    games.extend(heroic_games(home));
    games.extend(native_wt);
    Ok(games)
}

/// [`discover`] using `$HOME`. Linux only.
#[cfg(target_os = "linux")]
pub fn discover_default() -> Result<Vec<Game>> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| Error::NotFound("HOME".into()))?;
    discover(&home)
}

/// [`discover`] using `$HOME`. Linux only.
#[cfg(not(target_os = "linux"))]
pub fn discover_default() -> Result<Vec<Game>> {
    Err(Error::Unsupported(
        "game discovery is implemented for Linux only".into(),
    ))
}

fn canonical(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn read_dir_sorted(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    out.sort();
    out
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ---------------------------------------------------------------- Steam

/// Steam client roots, including the Flatpak install.
pub fn steam_roots(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
}

/// Library paths listed in `steamapps/libraryfolders.vdf` (new and old formats).
pub fn parse_library_folders(text: &str) -> Result<Vec<PathBuf>> {
    let top = vdf::parse(text)?;
    let folders = vdf::get(&top, "libraryfolders")
        .and_then(Node::as_map)
        .ok_or_else(|| Error::Config("libraryfolders.vdf: no libraryfolders block".into()))?;
    let mut out = Vec::new();
    for (key, value) in folders {
        match value {
            Node::Map(entries) => {
                if let Some(p) = vdf::get_str(entries, "path") {
                    out.push(PathBuf::from(p));
                }
            }
            Node::Str(p) if key.parse::<u32>().is_ok() => out.push(PathBuf::from(p)),
            Node::Str(_) => {}
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppManifest {
    pub appid: u32,
    pub name: String,
    pub installdir: String,
}

/// Parses `appmanifest_<appid>.acf`.
pub fn parse_app_manifest(text: &str) -> Result<AppManifest> {
    let top = vdf::parse(text)?;
    let state = vdf::get(&top, "AppState")
        .and_then(Node::as_map)
        .ok_or_else(|| Error::Config("appmanifest: no AppState block".into()))?;
    let field = |k: &str| {
        vdf::get_str(state, k)
            .map(str::to_string)
            .ok_or_else(|| Error::Config(format!("appmanifest: missing {k}")))
    };
    Ok(AppManifest {
        appid: field("appid")?
            .parse()
            .map_err(|_| Error::Config("appmanifest: bad appid".into()))?,
        name: field("name")?,
        installdir: field("installdir")?,
    })
}

fn steam_games(home: &Path) -> Vec<Game> {
    let mut libs: Vec<PathBuf> = Vec::new();
    for root in steam_roots(home) {
        if !root.join("steamapps").is_dir() {
            continue;
        }
        libs.push(root.clone());
        if let Ok(text) = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
            libs.extend(parse_library_folders(&text).unwrap_or_default());
        }
    }
    let mut seen = HashSet::new();
    libs.retain(|p| seen.insert(canonical(p)));

    let mut games = Vec::new();
    for lib in libs {
        let steamapps = lib.join("steamapps");
        for manifest in read_dir_sorted(&steamapps) {
            let name = file_name(&manifest);
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&manifest) else {
                continue;
            };
            let Ok(app) = parse_app_manifest(&text) else {
                continue;
            };
            if is_steam_tool(&app.name) {
                continue;
            }
            let pfx = steamapps
                .join("compatdata")
                .join(app.appid.to_string())
                .join("pfx");
            let (prefix, kind) = if pfx.is_dir() {
                (Some(pfx), Kind::Proton)
            } else {
                (None, Kind::Native)
            };
            games.push(Game {
                name: app.name,
                source: Source::Steam { appid: app.appid },
                prefix,
                install_dir: Some(steamapps.join("common").join(&app.installdir)),
                kind,
            });
        }
    }
    games
}

/// Proton, Steam runtimes and redistributables show up as apps but aren't games.
fn is_steam_tool(name: &str) -> bool {
    const TOOLS: [&str; 4] = [
        "Proton",
        "Steam Linux Runtime",
        "Steamworks Common Redistributables",
        "Steam Runtime",
    ];
    TOOLS.iter().any(|t| name.starts_with(t))
}

/// Native Linux War Thunder: from the Steam install (`linux64/aces`), or a
/// standalone install in `~/WarThunder` / `~/.local/share/WarThunder`.
fn native_war_thunder(home: &Path, steam: &[Game]) -> Vec<Game> {
    let mut found: Vec<Game> = Vec::new();
    let mut push = |install: PathBuf| {
        if !found
            .iter()
            .any(|g| g.install_dir.as_deref() == Some(install.as_path()))
        {
            found.push(Game {
                name: "War Thunder (native Linux)".into(),
                source: Source::Native,
                prefix: None,
                install_dir: Some(install),
                kind: Kind::Native,
            });
        }
    };
    for g in steam {
        if let Source::Steam { appid } = g.source
            && appid == WAR_THUNDER_APPID
            && let Some(dir) = &g.install_dir
            && dir.join("linux64/aces").exists()
        {
            push(dir.clone());
        }
    }
    for dir in [
        home.join("WarThunder"),
        home.join(".local/share/WarThunder"),
    ] {
        if dir.join("launcher").is_file() || dir.join("linux64/aces").exists() {
            push(dir);
        }
    }
    found
}

// ---------------------------------------------------------------- Lutris

/// Extracts `name` and `game: prefix:` from a Lutris game YAML file. Only the
/// subset Lutris writes is handled (plain `key: value` lines, indentation).
pub fn parse_lutris_game(text: &str) -> (Option<String>, Option<PathBuf>) {
    let mut section = String::new();
    let mut name = None;
    let mut prefix = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let indented = raw.starts_with(' ') || raw.starts_with('\t');
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), unquote(value.trim()));
        if !indented {
            section = key.to_string();
            if key == "name" && !value.is_empty() {
                name = Some(value);
            }
        } else if section == "game" && key == "prefix" && !value.is_empty() {
            prefix = Some(PathBuf::from(value));
        }
    }
    (name, prefix)
}

fn unquote(v: &str) -> String {
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1].to_string()
    } else if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        v[1..v.len() - 1].replace("''", "'")
    } else {
        v.to_string()
    }
}

fn lutris_games(home: &Path) -> Vec<Game> {
    let mut games = Vec::new();
    for path in read_dir_sorted(&home.join(".local/share/lutris/games")) {
        if path.extension().is_none_or(|e| e != "yml") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let (name, prefix) = parse_lutris_game(&text);
        let Some(prefix) = prefix else {
            continue;
        };
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        games.push(Game {
            name: name.or(stem).unwrap_or_default(),
            source: Source::Lutris,
            prefix: Some(prefix),
            install_dir: None,
            kind: Kind::Proton,
        });
    }
    games
}

// ---------------------------------------------------------------- Heroic

/// Parses a Heroic `GamesConfig/<appname>.json`. Returns `(appname, winePrefix)`
/// for each entry that has a `winePrefix`.
pub fn parse_heroic_games_config(text: &str) -> Result<Vec<(String, PathBuf)>> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| Error::Config(format!("heroic json: {e}")))?;
    let obj = value
        .as_object()
        .ok_or_else(|| Error::Config("heroic json: top level is not an object".into()))?;
    Ok(obj
        .iter()
        .filter_map(|(app, cfg)| {
            let prefix = cfg.get("winePrefix")?.as_str()?;
            (!prefix.is_empty()).then(|| (app.clone(), PathBuf::from(prefix)))
        })
        .collect())
}

fn heroic_games(home: &Path) -> Vec<Game> {
    let mut games = Vec::new();
    for path in read_dir_sorted(&home.join(".config/heroic/GamesConfig")) {
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(entries) = parse_heroic_games_config(&text) else {
            continue;
        };
        for (app, prefix) in entries {
            games.push(Game {
                name: app,
                source: Source::Heroic,
                prefix: Some(prefix),
                install_dir: None,
                kind: Kind::Proton,
            });
        }
    }
    games
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARYFOLDERS: &str = r#""libraryfolders"
{
	"0"
	{
		"path"		"/home/u/.local/share/Steam"
		"apps"
		{
			"228980"		"1"
		}
	}
	"1"
	{
		"path"		"/mnt/games/SteamLibrary"
	}
}
"#;

    const MANIFEST: &str = r#""AppState"
{
	"appid"		"236390"
	"name"		"War Thunder"
	"installdir"		"War Thunder"
}
"#;

    #[test]
    fn library_folders_new_format() {
        assert_eq!(
            parse_library_folders(LIBRARYFOLDERS).unwrap(),
            vec![
                PathBuf::from("/home/u/.local/share/Steam"),
                PathBuf::from("/mnt/games/SteamLibrary")
            ]
        );
    }

    #[test]
    fn library_folders_old_format() {
        let old =
            "\"LibraryFolders\"\n{\n\t\"TimeNextStatsReport\"\t\"1\"\n\t\"1\"\t\"/mnt/old\"\n}\n";
        assert_eq!(
            parse_library_folders(old).unwrap(),
            vec![PathBuf::from("/mnt/old")]
        );
    }

    #[test]
    fn app_manifest() {
        let app = parse_app_manifest(MANIFEST).unwrap();
        assert_eq!(
            app,
            AppManifest {
                appid: 236390,
                name: "War Thunder".into(),
                installdir: "War Thunder".into()
            }
        );
        assert!(parse_app_manifest("\"AppState\" { \"name\" \"x\" }").is_err());
    }

    #[test]
    fn lutris_yaml() {
        let yml = "game:\n  exe: /x/y.exe\n  prefix: /home/u/Games/prefix\n  wine: wine-ge\nname: Some Game\nrunner: wine\n";
        let (name, prefix) = parse_lutris_game(yml);
        assert_eq!(name.as_deref(), Some("Some Game"));
        assert_eq!(prefix, Some(PathBuf::from("/home/u/Games/prefix")));

        let quoted = "name: 'It''s: Quoted'\ngame:\n  prefix: \"/p q\"\n";
        let (name, prefix) = parse_lutris_game(quoted);
        assert_eq!(name.as_deref(), Some("It's: Quoted"));
        assert_eq!(prefix, Some(PathBuf::from("/p q")));

        let native = "game:\n  exe: /bin/x\nname: Native\n";
        assert_eq!(parse_lutris_game(native).1, None);
    }

    #[test]
    fn heroic_config() {
        let json = r#"{ "1234": { "winePrefix": "/home/u/Games/heroic/prefixes/x", "wineVersion": {"name": "Proton"} }, "9": { "other": 1 } }"#;
        let parsed = parse_heroic_games_config(json).unwrap();
        assert_eq!(
            parsed,
            vec![(
                "1234".to_string(),
                PathBuf::from("/home/u/Games/heroic/prefixes/x")
            )]
        );
        assert!(parse_heroic_games_config("[1]").is_err());
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn discovers_fixture_home() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let steam = home.join(".local/share/Steam");
        let lib2 = home.join("games/SteamLibrary");
        // Steam root, with a second library listed in libraryfolders.vdf.
        write(
            &steam.join("steamapps/libraryfolders.vdf"),
            &LIBRARYFOLDERS.replace("/mnt/games/SteamLibrary", &lib2.display().to_string()),
        );
        write(&steam.join("steamapps/appmanifest_236390.acf"), MANIFEST);
        fs::create_dir_all(steam.join("steamapps/compatdata/236390/pfx")).unwrap();
        // Second library: a Native (no compatdata) game.
        write(
            &lib2.join("steamapps/appmanifest_1000.acf"),
            "\"AppState\" { \"appid\" \"1000\" \"name\" \"Native Thing\" \"installdir\" \"NativeThing\" }",
        );
        // Native War Thunder files in the Steam install.
        fs::create_dir_all(steam.join("steamapps/common/War Thunder/linux64")).unwrap();
        fs::write(steam.join("steamapps/common/War Thunder/linux64/aces"), "").unwrap();
        // Standalone native install.
        write(&home.join("WarThunder/launcher"), "");
        // Lutris and Heroic.
        write(
            &home.join(".local/share/lutris/games/foo-1.yml"),
            "game:\n  prefix: /lutris/prefix\nname: Foo\n",
        );
        write(
            &home.join(".config/heroic/GamesConfig/abc.json"),
            r#"{"abc": {"winePrefix": "/heroic/prefix"}}"#,
        );

        let games = discover(home).unwrap();
        let find = |n: &str| games.iter().find(|g| g.name == n).unwrap();

        let wt = find("War Thunder");
        assert_eq!(wt.source, Source::Steam { appid: 236390 });
        assert_eq!(wt.kind, Kind::Proton);
        assert_eq!(
            wt.prefix,
            Some(steam.join("steamapps/compatdata/236390/pfx"))
        );
        assert_eq!(
            wt.install_dir,
            Some(steam.join("steamapps/common/War Thunder"))
        );

        let native = find("Native Thing");
        assert_eq!(native.source, Source::Steam { appid: 1000 });
        assert_eq!(native.kind, Kind::Native);
        assert_eq!(native.prefix, None);

        let lutris = find("Foo");
        assert_eq!(lutris.source, Source::Lutris);
        assert_eq!(lutris.prefix, Some(PathBuf::from("/lutris/prefix")));

        let heroic = find("abc");
        assert_eq!(heroic.source, Source::Heroic);
        assert_eq!(heroic.prefix, Some(PathBuf::from("/heroic/prefix")));

        let wt_native: Vec<&Game> = games
            .iter()
            .filter(|g| g.source == Source::Native)
            .collect();
        assert_eq!(wt_native.len(), 2);
        assert!(wt_native.iter().all(|g| g.kind == Kind::Native));
    }

    #[test]
    fn empty_home_yields_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(discover(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn steam_roots_are_deduplicated() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let real = home.join(".local/share/Steam");
        write(
            &real.join("steamapps/appmanifest_5.acf"),
            "\"AppState\" { \"appid\" \"5\" \"name\" \"Five\" \"installdir\" \"F\" }",
        );
        #[cfg(unix)]
        {
            fs::create_dir_all(home.join(".steam")).unwrap();
            std::os::unix::fs::symlink(&real, home.join(".steam/steam")).unwrap();
        }
        let games = discover(home).unwrap();
        assert_eq!(games.iter().filter(|g| g.name == "Five").count(), 1);
    }

    #[test]
    fn steam_tools_are_not_games() {
        for n in [
            "Proton 9.0",
            "Proton Experimental",
            "Proton EasyAntiCheat Runtime",
            "Steam Linux Runtime 3.0 (sniper)",
            "Steamworks Common Redistributables",
        ] {
            assert!(is_steam_tool(n), "{n}");
        }
        for n in [
            "War Thunder",
            "DCS World Steam Edition",
            "IL-2 Sturmovik: Great Battles",
        ] {
            assert!(!is_steam_tool(n), "{n}");
        }
    }
}
