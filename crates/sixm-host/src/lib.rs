//! SixM's in-game host, without the game.
//!
//! A host is the part of SixM that lives inside the game process (issue #2).
//! This crate is everything of it that needs nothing from a game build: the
//! frame loop that carries the client, the local player handed to the server
//! every frame, and a character kept for each other player in range, created,
//! moved and removed as the server streams them. It is tested against a
//! stand-in for the game, not in the game.
//!
//! What the game has to provide is the [`Game`] trait. Nothing implements it
//! for the real game, and three pieces are missing around it:
//!
//! 1. **A loader** that gets the host into the game process.
//! 2. **A hook on the thread natives may be called from**, which calls
//!    [`Host::frame`] once per frame.
//! 3. **An implementation of [`Game`]**: reading the local player (#3),
//!    creating, placing and removing characters (#16), and calling natives.
//!
//! All three need knowledge of a running game build, which SixM does not take
//! from other projects. See `docs/game-integration.md`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use sixm_client::{Client, ClientListener, GameBridge};

pub use sixm_client::{flags, ClientOptions, EntityState};

/// How many times a frame lets the client's tasks run. Enough for a message
/// to be read, handled and answered within one frame.
const PUMP_ROUNDS: usize = 4;

/// What the host needs from the game. Every method is called from
/// [`Host::frame`], on the thread that calls it.
pub trait Game: 'static {
    /// The game's own reference to a character it created for SixM.
    type Character;

    /// The local player as the protocol carries it: position in metres,
    /// heading in degrees, velocity in metres per second, model key and
    /// [`flags`]. `None` when there is no player to read, such as during a
    /// loading screen. The seat is the server's to give and is ignored here.
    fn local_player(&self) -> Option<EntityState>;

    /// Make a character of `model` for another player. `None` when it cannot
    /// be made now; the host asks again on a later frame. `model` is `0` while
    /// the player's model is unknown, such as before their first state
    /// arrives: make a default, or return `None` to wait for it. When the
    /// model changes, the character is removed and made again.
    fn create_character(&self, model: u64) -> Option<Self::Character>;

    /// Put the character where the other player is drawn this frame.
    fn place_character(&self, character: &Self::Character, state: &EntityState);

    /// Remove a character the host no longer needs.
    fn remove_character(&self, character: Self::Character);

    /// Whether this game build has the native `id`. SixM ships no ids: what
    /// an id means is between the host and the scripts written for it.
    fn native_exists(&self, _id: u64) -> bool {
        false
    }

    /// Call native `id` for a script, with arguments packed as described in
    /// `docs/natives.md`. Refuse ids the host does not know, and anything that
    /// reaches the game's own online services.
    fn invoke_native(&self, _id: u64, _args: &[u64], _ret: &mut [u64]) -> Result<(), String> {
        Err("this host calls no natives".to_string())
    }

    /// Script output and script errors.
    fn log(&self, _line: &str) {}
}

/// Where the connection stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    /// The connection ended, with why.
    Disconnected(String),
    /// The connection never opened, with why.
    Failed(String),
}

/// The client, carried frame by frame inside the game.
pub struct Host<G: Game> {
    runtime: tokio::runtime::Runtime,
    local: tokio::task::LocalSet,
    game: Rc<G>,
    link: Rc<Link<G>>,
    /// A character for each other player in range, by player id.
    characters: BTreeMap<u16, Shown<G::Character>>,
}

struct Shown<C> {
    model: u64,
    character: C,
}

/// What the client's tasks share with the host.
struct Link<G> {
    game: Rc<G>,
    status: RefCell<Status>,
    client: RefCell<Option<Client>>,
}

impl<G: Game> ClientListener for Link<G> {
    fn print(&self, line: &str) {
        self.game.log(line);
    }

    fn disconnected(&self, reason: &str) {
        *self.status.borrow_mut() = Status::Disconnected(reason.to_string());
    }
}

/// Native calls from scripts, served by the game.
struct Natives<G>(Rc<G>);

impl<G: Game> GameBridge for Natives<G> {
    fn native_exists(&self, id: u64) -> bool {
        self.0.native_exists(id)
    }

    fn invoke_native(&self, id: u64, args: &[u64], ret: &mut [u64]) -> Result<(), String> {
        self.0.invoke_native(id, args, ret)
    }
}

impl<G: Game> Host<G> {
    /// Start connecting. Returns at once: the connection is made over the
    /// next frames, and [`Host::frame`] says how it went.
    pub fn start(options: ClientOptions, game: G) -> std::io::Result<Host<G>> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let game = Rc::new(game);
        let link = Rc::new(Link {
            game: game.clone(),
            status: RefCell::new(Status::Connecting),
            client: RefCell::new(None),
        });
        let local = tokio::task::LocalSet::new();
        let task_link = link.clone();
        let natives: Rc<dyn GameBridge> = Rc::new(Natives(game.clone()));
        local.spawn_local(async move {
            let listener: Rc<dyn ClientListener> = task_link.clone();
            match Client::connect_with_game(options, listener, Some(natives)).await {
                Ok(client) => {
                    // A server that dropped the client at once has already said so.
                    let mut status = task_link.status.borrow_mut();
                    if *status == Status::Connecting {
                        *status = Status::Connected;
                    }
                    *task_link.client.borrow_mut() = Some(client);
                }
                Err(reason) => *task_link.status.borrow_mut() = Status::Failed(reason),
            }
        });
        Ok(Host {
            runtime,
            local,
            game,
            link,
            characters: BTreeMap::new(),
        })
    }

    /// One frame: hand the local player to the client, let the client do its
    /// work (network, timers, scripts), then bring the other players'
    /// characters up to date. Call it once per frame from the thread natives
    /// may be called from.
    pub fn frame(&mut self) -> Status {
        if let Some(client) = self.client() {
            if let Some(state) = self.game.local_player() {
                let state = EntityState {
                    vehicle: 0,
                    seat: 0,
                    ..state
                };
                if state.is_sane() {
                    client.set_state(state);
                }
            }
        }
        self.pump();
        self.show_players();
        self.status()
    }

    pub fn status(&self) -> Status {
        self.link.status.borrow().clone()
    }

    /// The client while connected: for events, commands and the rest of its API.
    pub fn client(&self) -> Option<Client> {
        if *self.link.status.borrow() != Status::Connected {
            return None;
        }
        self.link.client.borrow().clone()
    }

    pub fn game(&self) -> &G {
        &self.game
    }

    fn pump(&self) {
        self.runtime.block_on(self.local.run_until(async {
            for _ in 0..PUMP_ROUNDS {
                tokio::task::yield_now().await;
            }
        }));
    }

    /// A character for each other player in range, of their current model,
    /// where they are drawn now. None at all once disconnected.
    fn show_players(&mut self) {
        let wanted: BTreeMap<u16, EntityState> = match self.client() {
            Some(client) => client
                .players()
                .iter()
                .filter_map(|player| client.smoothed_state(player.id).map(|s| (player.id, s)))
                .collect(),
            None => BTreeMap::new(),
        };
        let stale: Vec<u16> = self
            .characters
            .iter()
            .filter(|(id, shown)| wanted.get(id).map_or(true, |s| s.model != shown.model))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some(shown) = self.characters.remove(&id) {
                self.game.remove_character(shown.character);
            }
        }
        for (id, state) in &wanted {
            if !self.characters.contains_key(id) {
                let Some(character) = self.game.create_character(state.model) else {
                    continue;
                };
                self.characters.insert(
                    *id,
                    Shown {
                        model: state.model,
                        character,
                    },
                );
            }
            self.game
                .place_character(&self.characters[id].character, state);
        }
    }
}

impl<G: Game> Drop for Host<G> {
    /// Leave the server and remove every character the host made.
    fn drop(&mut self) {
        if let Some(client) = self.client() {
            client.disconnect("Leaving.");
            self.pump();
        }
        for (_, shown) in std::mem::take(&mut self.characters) {
            self.game.remove_character(shown.character);
        }
    }
}
