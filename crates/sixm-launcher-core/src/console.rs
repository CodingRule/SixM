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

pub const HELP: &str = "\
connect <address> [secure]   join a server, e.g. connect 127.0.0.1:30120
disconnect                   leave the server
status                       where this launcher is connected
players                      who is on the server
name [new name]              show or change your player name
servers                      refresh the server list
favourite add|remove|list    manage favourite servers
master add|remove|list       manage master lists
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
