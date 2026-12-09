//! The launcher's command line. This module only says what a line means;
//! [`crate::Launcher`] does it.

use crate::settings::canonical_address;

/// What a line typed into the console asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `connect <address> [secure]`
    Connect {
        address: String,
        secure: bool,
    },
    Disconnect,
    /// `quit`: close the launcher.
    Quit,
    Clear,
    Help,
    Status,
    /// `players`: who is on the server this launcher is connected to.
    Players,
    /// `name` shows the player's name, `name <new>` changes it.
    Name(Option<String>),
    /// `servers`: refresh the browser and print what it found.
    Servers,
    /// `favourite add|remove <address>`, `favourite list` (`favorite` and `fav` work too)
    Favorite(ListEdit),
    /// `master add|remove <address>`, `master list`
    Master(ListEdit),
    /// `runtime ...`: the optional game runtime.
    Runtime(RuntimeCommand),
    /// `dev [address]`: start the runtime and join a development server.
    Dev(String),
    /// Anything else is for the server: its resources' commands.
    Forward(String),
    /// A known command used wrongly; the text says how to use it.
    Usage(&'static str),
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListEdit {
    Add(String),
    Remove(String),
    List,
}

/// What `runtime` is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeCommand {
    Status,
    Help,
    /// `runtime use <id>`; `none` gives an empty id.
    Use(String),
    /// `runtime path <folder>`; `auto` gives an empty path.
    Path(String),
    /// `runtime game <folder>`; `auto` gives an empty path.
    Game(String),
    /// `runtime profile <name>`; `auto` gives an empty name.
    Profile(String),
    /// `runtime mods on|off`
    Mods(bool),
    Start,
    Stop,
}

pub const RUNTIME_HELP: &str = "\
An optional, separate program that runs the game, for development. Experimental.
runtime                      what is chosen, whether it was found, what is wrong
runtime use larp|gimzzy|none choose a runtime, or none
runtime path <folder>|auto   where it is installed (auto: look in the usual places)
runtime game <folder>|auto   your own copy of the game (auto: what the runtime's setup saved)
runtime profile <name>|auto  the console model it shows the game (series-x, series-s)
runtime mods on|off          let the runtime load the mods in its own folders
runtime start                start it; what it prints is shown here and kept in a log file
runtime stop                 stop it, and the game with it
dev [address]                start it and join a server (default 127.0.0.1:30120)";

pub const HELP: &str = "\
connect <address> [secure]   join a server, e.g. connect 127.0.0.1:30120
disconnect                   leave the server
status                       where this launcher is connected
players                      who is on the server
name [new name]              show or change your player name
servers                      refresh the server list
favourite add|remove|list    manage favourite servers
master add|remove|list       manage master lists
runtime                      an optional game runtime for development (runtime help)
dev [address]                start the runtime and join a development server
clear                        empty the console
quit                         close the launcher
Anything else is sent to the server you are connected to.";

fn list_edit(rest: &str, usage: &'static str) -> Result<ListEdit, &'static str> {
    let (verb, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let value = value.trim();
    match (verb, value.is_empty()) {
        ("list" | "", true) => Ok(ListEdit::List),
        ("add", false) => Ok(ListEdit::Add(value.to_string())),
        ("remove" | "rm" | "delete", false) => Ok(ListEdit::Remove(value.to_string())),
        _ => Err(usage),
    }
}

/// Read one line. A leading `/` is allowed and ignored, as in a game chat.
pub fn parse(line: &str) -> Command {
    let raw = line.trim();
    if raw.is_empty() {
        return Command::Empty;
    }
    let bare = raw.strip_prefix('/').unwrap_or(raw);
    let (word, rest) = bare.split_once(char::is_whitespace).unwrap_or((bare, ""));
    let rest = rest.trim();
    match word.to_ascii_lowercase().as_str() {
        "connect" | "join" => {
            const USAGE: &str = "usage: connect <address> [secure]   e.g. connect 127.0.0.1:30120";
            let mut parts = rest.split_whitespace();
            let (Some(target), flag, None) = (parts.next(), parts.next(), parts.next()) else {
                return Command::Usage(USAGE);
            };
            // sixm://host:port, as a link would spell it.
            let (target, mut secure) = match target.split_once("://") {
                Some(("sixm", rest)) => (rest, false),
                Some(("sixms", rest)) => (rest, true),
                Some(_) => return Command::Usage(USAGE),
                None => (target, false),
            };
            match flag {
                Some("secure" | "tls" | "--secure") => secure = true,
                Some(_) => return Command::Usage(USAGE),
                None => {}
            }
            match canonical_address(target.trim_end_matches('/')) {
                Some(address) => Command::Connect { address, secure },
                None => Command::Usage(USAGE),
            }
        }
        "disconnect" | "leave" => Command::Disconnect,
        "quit" | "exit" => Command::Quit,
        "clear" | "cls" => Command::Clear,
        "help" | "?" => Command::Help,
        "status" => Command::Status,
        "players" if rest.is_empty() => Command::Players,
        "name" => Command::Name((!rest.is_empty()).then(|| rest.to_string())),
        "servers" | "refresh" => Command::Servers,
        "favorite" | "favourite" | "fav" => {
            match list_edit(
                rest,
                "usage: favourite add|remove <address>, or favourite list",
            ) {
                Ok(edit) => Command::Favorite(edit),
                Err(usage) => Command::Usage(usage),
            }
        }
        "master" | "masters" => {
            match list_edit(rest, "usage: master add|remove <address>, or master list") {
                Ok(edit) => Command::Master(edit),
                Err(usage) => Command::Usage(usage),
            }
        }
        "runtime" | "rt" => {
            const USAGE: &str =
                "usage: runtime [use|path|game|profile|mods|start|stop|help]   see: runtime help";
            let (verb, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let value = value.trim();
            // `auto` and `none` clear a setting.
            let or_empty = |value: &str| match value.to_ascii_lowercase().as_str() {
                "auto" | "none" | "default" => String::new(),
                _ => value.to_string(),
            };
            Command::Runtime(
                match (verb.to_ascii_lowercase().as_str(), value.is_empty()) {
                    ("" | "status", true) => RuntimeCommand::Status,
                    ("help" | "?", true) => RuntimeCommand::Help,
                    ("start" | "launch", true) => RuntimeCommand::Start,
                    ("stop" | "kill", true) => RuntimeCommand::Stop,
                    ("use", false) => RuntimeCommand::Use(or_empty(value).to_ascii_lowercase()),
                    ("path", false) => RuntimeCommand::Path(or_empty(value)),
                    ("game", false) => RuntimeCommand::Game(or_empty(value)),
                    ("profile" | "console", false) => {
                        RuntimeCommand::Profile(or_empty(value).to_ascii_lowercase())
                    }
                    ("mods", false) => match value.to_ascii_lowercase().as_str() {
                        "on" | "yes" | "1" => RuntimeCommand::Mods(true),
                        "off" | "no" | "0" => RuntimeCommand::Mods(false),
                        _ => return Command::Usage("usage: runtime mods on|off"),
                    },
                    _ => return Command::Usage(USAGE),
                },
            )
        }
        "dev" => {
            let target = if rest.is_empty() { "127.0.0.1" } else { rest };
            match canonical_address(target) {
                Some(address) if !target.contains(char::is_whitespace) => Command::Dev(address),
                _ => Command::Usage("usage: dev [address]   e.g. dev 127.0.0.1:30120"),
            }
        }
        _ => Command::Forward(raw.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connect(address: &str, secure: bool) -> Command {
        Command::Connect {
            address: address.to_string(),
            secure,
        }
    }

    #[test]
    fn connect_takes_an_address_in_the_usual_spellings() {
        assert_eq!(
            parse("connect 127.0.0.1"),
            connect("127.0.0.1:30120", false)
        );
        assert_eq!(
            parse("  /Connect Play.Example.com:443 secure "),
            connect("play.example.com:443", true)
        );
        assert_eq!(
            parse("connect sixm://10.0.0.5:30121/"),
            connect("10.0.0.5:30121", false)
        );
        assert_eq!(
            parse("connect sixms://play.example.com:443"),
            connect("play.example.com:443", true)
        );
        assert_eq!(parse("join [::1]:30120"), connect("[::1]:30120", false));
        for bad in [
            "connect",
            "connect a b c",
            "connect host nonsense",
            "connect http://host",
            "connect host:0",
            "connect user@host",
        ] {
            assert!(matches!(parse(bad), Command::Usage(_)), "{bad}");
        }
    }

    #[test]
    fn launcher_commands_are_recognised_whatever_their_case() {
        assert_eq!(parse("DISCONNECT"), Command::Disconnect);
        assert_eq!(parse("/quit"), Command::Quit);
        assert_eq!(parse("cls"), Command::Clear);
        assert_eq!(parse("?"), Command::Help);
        assert_eq!(parse("status"), Command::Status);
        assert_eq!(parse("players"), Command::Players);
        assert_eq!(parse("name"), Command::Name(None));
        assert_eq!(
            parse("name  Alice Smith "),
            Command::Name(Some("Alice Smith".into()))
        );
        assert_eq!(parse("refresh"), Command::Servers);
        assert_eq!(parse(""), Command::Empty);
        assert_eq!(parse("   "), Command::Empty);
    }

    #[test]
    fn lists_are_edited_with_add_remove_and_list() {
        assert_eq!(parse("favorite"), Command::Favorite(ListEdit::List));
        assert_eq!(parse("fav list"), Command::Favorite(ListEdit::List));
        assert_eq!(
            parse("favourite add host:1"),
            Command::Favorite(ListEdit::Add("host:1".into()))
        );
        assert_eq!(
            parse("master remove http://x"),
            Command::Master(ListEdit::Remove("http://x".into()))
        );
        assert!(matches!(parse("favorite add"), Command::Usage(_)));
        assert!(matches!(parse("master frobnicate x"), Command::Usage(_)));
    }

    #[test]
    fn the_runtime_is_chosen_set_up_and_started_from_the_console() {
        let runtime = |line: &str| match parse(line) {
            Command::Runtime(command) => command,
            other => panic!("{line}: {other:?}"),
        };
        assert_eq!(runtime("runtime"), RuntimeCommand::Status);
        assert_eq!(runtime("/rt status"), RuntimeCommand::Status);
        assert_eq!(runtime("runtime help"), RuntimeCommand::Help);
        assert_eq!(
            runtime("runtime use LARP"),
            RuntimeCommand::Use("larp".into())
        );
        assert_eq!(
            runtime("runtime use none"),
            RuntimeCommand::Use(String::new())
        );
        assert_eq!(
            runtime("runtime path C:\\My Games\\Larp"),
            RuntimeCommand::Path("C:\\My Games\\Larp".into())
        );
        assert_eq!(
            runtime("runtime path auto"),
            RuntimeCommand::Path(String::new())
        );
        assert_eq!(
            runtime("runtime game D:\\game"),
            RuntimeCommand::Game("D:\\game".into())
        );
        assert_eq!(
            runtime("runtime profile Series-S"),
            RuntimeCommand::Profile("series-s".into())
        );
        assert_eq!(runtime("runtime mods off"), RuntimeCommand::Mods(false));
        assert_eq!(runtime("runtime start"), RuntimeCommand::Start);
        assert_eq!(runtime("runtime stop"), RuntimeCommand::Stop);
        for bad in [
            "runtime frobnicate",
            "runtime path",
            "runtime start now",
            "runtime mods maybe",
        ] {
            assert!(matches!(parse(bad), Command::Usage(_)), "{bad}");
        }
        assert_eq!(parse("dev"), Command::Dev("127.0.0.1:30120".into()));
        assert_eq!(
            parse("dev 10.0.0.5:30121"),
            Command::Dev("10.0.0.5:30121".into())
        );
        assert!(matches!(parse("dev a b"), Command::Usage(_)));
    }

    #[test]
    fn everything_else_goes_to_the_server_untouched() {
        assert_eq!(
            parse("say hello world"),
            Command::Forward("say hello world".into())
        );
        assert_eq!(parse(" /me waves "), Command::Forward("/me waves".into()));
        // `players` with arguments is somebody's resource command, not ours.
        assert_eq!(
            parse("players near"),
            Command::Forward("players near".into())
        );
    }
}
