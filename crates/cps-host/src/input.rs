//! Per-frame logical input routing from keyboard and pads.

use crate::bindings::{key_to_name, BindingsTable, PadBindings, Press};
use crate::keys::{Key, Keyboard};
use crate::pads::{PadButton, PadFrame, PadState};

pub use crate::bindings::{MenuBindings, DEFAULT_MENU_KEYS};

/// Which device drives a player side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Auto,
    Keyboard,
    Pad1,
    Pad2,
}

impl Device {
    pub const ALL: [Device; 4] = [Device::Auto, Device::Keyboard, Device::Pad1, Device::Pad2];

    pub const fn label(self) -> &'static str {
        match self {
            Device::Auto => "AUTO",
            Device::Keyboard => "KEYBOARD",
            Device::Pad1 => "PAD 1",
            Device::Pad2 => "PAD 2",
        }
    }
}

/// One player's logical inputs: directions (right, left, down, up) and six
/// attack buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerInputs {
    pub directions: [bool; 4],
    pub buttons: [bool; 6],
}

/// Front-end navigation keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuKeys {
    pub confirm: bool,
    pub back: bool,
    pub start: bool,
    pub tab_left: bool,
    pub tab_right: bool,
    pub filter: bool,
}

/// Everything held on one frame: both players, menu keys, cabinet switches,
/// per-side pad menu buttons, lost-pad flags, and the first pressed input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameInputs {
    pub p1: PlayerInputs,
    pub p2: PlayerInputs,
    pub menu: MenuKeys,
    pub cabinet: [bool; 5],
    pub pads: [Option<MenuKeys>; 2],
    pub pad_lost: [bool; 2],
    pub press: Option<Press>,
}

/// What drives a side on a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Keyboard,
    Pad(usize),
    Idle,
}

/// Tracks which pad each side has claimed under [`Device::Auto`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PadClaims {
    sides: [Claim; 2],
    lost_now: [bool; 2],
    last: [Option<PadState>; 2],
    home: Vec<(usize, usize)>,
    fresh: Vec<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Claim {
    #[default]
    Unclaimed,
    Pad(usize),
    Lost,
}

fn fixed_pad(device: Device) -> Option<usize> {
    match device {
        Device::Pad1 => Some(0),
        Device::Pad2 => Some(1),
        Device::Keyboard | Device::Auto => None,
    }
}

impl PadClaims {
    /// Update claims for one frame. Only a rising edge on a pad claims an
    /// `Auto` side; the first frame seen is a baseline. When `listening` is
    /// false (unfocused), nothing claims, but disconnects always record.
    pub fn update(&mut self, devices: [Device; 2], pads: &PadFrame, listening: bool) {
        self.lost_now = [false; 2];
        let rose: [bool; 2] = std::array::from_fn(|n| {
            if pads.lost[n] {
                self.last[n] = None;
            }
            let before = std::mem::replace(&mut self.last[n], pads.pads[n]);
            matches!((pads.pads[n], before), (Some(now), Some(before)) if now.rose_from(&before))
        });
        for side in 0..2 {
            match self.sides[side] {
                _ if devices[side] != Device::Auto => self.sides[side] = Claim::Unclaimed,
                Claim::Pad(n) if pads.lost[n] => {
                    self.sides[side] = Claim::Lost;
                    self.lost_now[side] = true;
                }
                Claim::Pad(n)
                    if (0..2).any(|other| fixed_pad(devices[other]) == Some(n)) =>
                {
                    self.sides[side] = Claim::Unclaimed;
                }
                _ => {}
            }
        }
        if !listening {
            return;
        }
        for n in 0..2 {
            if !rose[n] || (0..2).any(|side| fixed_pad(devices[side]) == Some(n)) {
                continue;
            }
            let id = pads.ids[n].unwrap_or(n);
            let holds = (0..2).find(|&side| self.sides[side] == Claim::Pad(n));
            let home = self
                .home
                .iter()
                .find(|(pad, _)| *pad == id)
                .map(|&(_, side)| side);
            let open = |side: usize, lost_too: bool| {
                devices[side] == Device::Auto
                    && (self.sides[side] == Claim::Unclaimed
                        || (lost_too && self.sides[side] == Claim::Lost))
            };
            let target = match (holds, home) {
                (Some(held), Some(home)) if home != held && open(home, false) => Some(home),
                (Some(_), _) => None,
                (None, Some(home)) if open(home, true) => Some(home),
                (None, _) => (0..2).find(|&side| open(side, true)),
            };
            if let Some(side) = target {
                if let Some(held) = holds {
                    self.sides[held] = Claim::Unclaimed;
                }
                self.sides[side] = Claim::Pad(n);
                self.fresh.push((side, n));
                if home.is_none() {
                    self.home.push((id, side));
                }
            }
        }
    }

    pub fn take_new(&mut self) -> Vec<(usize, usize)> {
        std::mem::take(&mut self.fresh)
    }

    pub fn holds(&self, n: usize) -> bool {
        self.sides.contains(&Claim::Pad(n))
    }
}

/// USB vendor id of Steam's virtual gamepad.
pub const STEAM_VENDOR: u16 = 0x28de;

/// Log line emitted when Steam's Desktop action set appears active.
pub const STEAM_DESKTOP_NOTE: &str =
    "the Steam Virtual Gamepad sends nothing while keys arrive: Steam's Desktop action set?";

/// Detects when a Steam Virtual Gamepad is connected and silent while arrows
/// or Enter arrive as keyboard events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SteamDesktopWatch {
    last: [Option<PadState>; 2],
    steam_sent: bool,
    keys_seen: bool,
    notice: bool,
    noted: bool,
}

impl SteamDesktopWatch {
    pub fn step(self, pads: &PadFrame, claims: &PadClaims, keys: bool) -> SteamDesktopWatch {
        let steam = |n: usize| pads.pads[n].is_some() && pads.vendors[n] == Some(STEAM_VENDOR);
        let mut next = self;
        let mut sent = false;
        for n in 0..2 {
            let before = if pads.lost[n] { None } else { self.last[n] };
            next.last[n] = pads.pads[n];
            let rose = matches!((pads.pads[n], before), (Some(now), Some(before)) if now.rose_from(&before));
            sent |= steam(n) && (rose || claims.holds(n));
        }
        next.steam_sent |= sent;
        next.keys_seen |= keys;
        next.notice = (0..2).any(steam) && !next.steam_sent && next.keys_seen;
        next
    }

    pub fn notice(&self) -> bool {
        self.notice
    }

    pub fn take_note(&mut self) -> Option<&'static str> {
        (self.notice && !self.noted).then(|| {
            self.noted = true;
            STEAM_DESKTOP_NOTE
        })
    }
}

pub fn steam_desktop_keys(keyboard: &Keyboard) -> bool {
    keyboard.has_focus()
        && [Key::Up, Key::Down, Key::Left, Key::Right, Key::Enter]
            .into_iter()
            .any(|k| keyboard.is_down(k))
}

pub fn claim_note(side: usize, pad: usize, name: &str) -> String {
    format!("P{} claimed by PAD {}: {name}", side + 1, pad + 1)
}

fn side_pad_lost(device: Device, side: usize, pads: &PadFrame, claims: &PadClaims) -> bool {
    match device {
        Device::Keyboard => false,
        Device::Auto => claims.lost_now[side],
        fixed => fixed_pad(fixed).is_some_and(|n| pads.lost[n]),
    }
}

pub fn source(device: Device, side: usize, pads: &PadFrame, claims: &PadClaims) -> Source {
    let pad = |n: usize| {
        if pads.pads[n].is_some() {
            Source::Pad(n)
        } else {
            Source::Idle
        }
    };
    match device {
        Device::Keyboard => Source::Keyboard,
        Device::Auto => match claims.sides[side] {
            Claim::Unclaimed => Source::Keyboard,
            Claim::Pad(n) => pad(n),
            Claim::Lost => Source::Idle,
        },
        fixed => pad(fixed_pad(fixed).expect("a fixed pad")),
    }
}

pub fn driving_pads(
    devices: [Device; 2],
    pads: &PadFrame,
    claims: &PadClaims,
) -> [Option<usize>; 2] {
    std::array::from_fn(|side| match source(devices[side], side, pads, claims) {
        Source::Pad(n) => Some(n),
        Source::Keyboard | Source::Idle => None,
    })
}

fn pad_player(pad: &PadState, bindings: &PadBindings) -> PlayerInputs {
    PlayerInputs {
        directions: std::array::from_fn(|i| pad.down(bindings.directions[i]) || pad.stick[i]),
        buttons: bindings.buttons.map(|b| pad.down(b)),
    }
}

fn pad_menu(pad: &PadState, buttons: &[PadButton; 5], filter: Option<PadButton>) -> MenuKeys {
    let [confirm, back, start, tab_left, tab_right] = buttons.map(|b| pad.down(b));
    MenuKeys {
        confirm,
        back,
        start,
        tab_left,
        tab_right,
        filter: filter.is_some_and(|b| pad.down(b)),
    }
}

pub fn frame_inputs_from(
    table: &BindingsTable,
    devices: [Device; 2],
    pads: &PadFrame,
    claims: &mut PadClaims,
    down: impl Fn(Key) -> bool,
    pressed: Option<Key>,
) -> FrameInputs {
    claims.update(devices, pads, true);
    let keys = [&table.p1, &table.p2];
    let pad_bindings = [&table.p1_pad, &table.p2_pad];
    let mut inputs = FrameInputs {
        menu: MenuKeys {
            confirm: down(table.menu.confirm),
            back: down(table.menu.back) || down(Key::Escape),
            start: down(table.menu.start),
            tab_left: down(table.menu.tab_left),
            tab_right: down(table.menu.tab_right),
            filter: table.menu.filter.is_some_and(&down),
        },
        cabinet: table.cabinet_inputs(&down),
        ..FrameInputs::default()
    };
    for side in 0..2 {
        let player = match source(devices[side], side, pads, claims) {
            Source::Keyboard => {
                let i = keys[side].inputs(&down);
                PlayerInputs {
                    directions: i.directions,
                    buttons: i.buttons,
                }
            }
            Source::Pad(n) => {
                let pad = pads.pads[n].expect("a connected pad");
                inputs.pads[side] = Some(pad_menu(&pad, &table.menu_pad, table.filter_pad));
                inputs.cabinet[2 + side] |= pad.down(PadButton::Options);
                inputs.cabinet[side] |= pad.down(PadButton::Share);
                pad_player(&pad, pad_bindings[side])
            }
            Source::Idle => PlayerInputs::default(),
        };
        if side == 0 {
            inputs.p1 = player;
        } else {
            inputs.p2 = player;
        }
        inputs.pad_lost[side] = side_pad_lost(devices[side], side, pads, claims);
    }
    inputs.press = match (pressed.and_then(|k| key_to_name(k).ok()), pads.pressed) {
        (Some(key), _) => Some(Press::Key(key)),
        (None, Some(b)) => Some(Press::Pad(b.name())),
        (None, None) => None,
    };
    inputs
}

pub fn frame_inputs(
    keyboard: &mut Keyboard,
    table: &BindingsTable,
    devices: [Device; 2],
    pads: &PadFrame,
    claims: &mut PadClaims,
) -> FrameInputs {
    if !keyboard.has_focus() {
        claims.update(devices, pads, false);
        return FrameInputs {
            pad_lost: std::array::from_fn(|side| side_pad_lost(devices[side], side, pads, claims)),
            ..FrameInputs::default()
        };
    }
    let pressed = keyboard.take_pressed();
    frame_inputs_from(table, devices, pads, claims, |k| keyboard.is_down(k), pressed)
}

/// Convenience pad reader for development launchers that OR pad inputs onto
/// keyboard inputs.
pub struct LauncherPads {
    reader: crate::pads::PadReader,
    frame: PadFrame,
}

impl LauncherPads {
    pub fn open() -> Self {
        let mut reader = crate::pads::PadReader::open();
        for note in reader.take_notes() {
            println!("pads: {note}");
        }
        LauncherPads {
            reader,
            frame: PadFrame::default(),
        }
    }

    pub fn poll(&mut self, focused: bool) {
        self.frame = self.reader.poll();
        for note in self.reader.take_notes() {
            println!("pads: {note}");
        }
        if !focused {
            self.frame.pads = [None; 2];
        }
    }

    pub fn player(
        &self,
        side: usize,
        keyboard: crate::bindings::Inputs,
        bindings: &PadBindings,
    ) -> crate::bindings::Inputs {
        let Some(pad) = self.frame.pads[side] else {
            return keyboard;
        };
        let p = pad_player(&pad, bindings);
        crate::bindings::Inputs {
            directions: std::array::from_fn(|i| keyboard.directions[i] || p.directions[i]),
            buttons: std::array::from_fn(|i| keyboard.buttons[i] || p.buttons[i]),
        }
    }

    pub fn cabinet(&self, mut keyboard: [bool; 5]) -> [bool; 5] {
        for (side, pad) in self.frame.pads.iter().enumerate() {
            if let Some(pad) = pad {
                keyboard[side] |= pad.down(PadButton::Share);
                keyboard[2 + side] |= pad.down(PadButton::Options);
            }
        }
        keyboard
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::{KeyCode, PhysicalKey};

    #[test]
    fn auto_claims_on_rising_edge_and_idles_on_disconnect() {
        let table = BindingsTable::default();
        let mut claims = PadClaims::default();
        let idle = PadFrame {
            pads: [Some(PadState::default()), None],
            seen: [true, false],
            ..PadFrame::default()
        };
        claims.update([Device::Auto; 2], &idle, true);
        assert_eq!(source(Device::Auto, 0, &idle, &claims), Source::Keyboard);

        let press = PadFrame {
            pads: [Some(PadState::holding(&[PadButton::Cross])), None],
            seen: [true, false],
            ..PadFrame::default()
        };
        claims.update([Device::Auto; 2], &press, true);
        assert_eq!(source(Device::Auto, 0, &press, &claims), Source::Pad(0));
        assert_eq!(source(Device::Auto, 1, &press, &claims), Source::Keyboard);

        let lost = PadFrame {
            pads: [None, None],
            seen: [true, false],
            lost: [true, false],
            ..PadFrame::default()
        };
        let inputs = frame_inputs_from(&table, [Device::Auto; 2], &lost, &mut claims, |_| false, None);
        assert_eq!(inputs.pad_lost, [true, false]);
        assert_eq!(source(Device::Auto, 0, &lost, &claims), Source::Idle);
    }

    #[test]
    fn frame_inputs_gates_on_focus() {
        let table = BindingsTable::default();
        let mut claims = PadClaims::default();
        let mut kb = Keyboard::focused();
        kb.key(PhysicalKey::Code(KeyCode::KeyA), true, false);
        kb.key(PhysicalKey::Code(KeyCode::Digit5), true, false);
        let inputs = frame_inputs(&mut kb, &table, [Device::Keyboard; 2], &PadFrame::default(), &mut claims);
        assert!(inputs.p1.buttons[0]);
        assert!(inputs.cabinet[0]);
        assert_eq!(inputs.press, Some(Press::Key("A")));
        kb.focus(false);
        assert_eq!(
            frame_inputs(&mut kb, &table, [Device::Keyboard; 2], &PadFrame::default(), &mut claims),
            FrameInputs::default()
        );
    }
}
