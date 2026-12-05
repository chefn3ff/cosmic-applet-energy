# Energy: a power applet for the COSMIC desktop

[![CI](https://github.com/chefn3ff/cosmic-applet-energy/actions/workflows/ci.yml/badge.svg)](https://github.com/chefn3ff/cosmic-applet-energy/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/chefn3ff/cosmic-applet-energy)](https://github.com/chefn3ff/cosmic-applet-energy/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

A COSMIC panel applet for laptop power in an Omarchy-style popup: battery state, a day of history, a charge limit and the power profile, in one place. Forked from [AceMythos/cosmic-power-monitor](https://github.com/AceMythos/cosmic-power-monitor).

| Popup | Panel |
|-------|-------|
| ![Popup](screenshots/popup.png) | ![Panel](screenshots/panel.png) |

## What it does

- **Panel:** a horizontal battery glyph that fills with the charge, with a bolt while charging.
- **Battery:** percentage, status, a charge bar with a tick at the charge limit, battery size, health, time to full or time left, and the charging or draining rate.
- **Battery history:** 24 hourly bars of the charge level from UPower, plus screen-on time and battery used over the last 24 hours.
- **Battery saver:** "Charge to only 80%" (system76-power charge thresholds) and "Top up to 100% once", which lifts the limit for one full charge and then puts it back.
- **Power profile:** Power-saver, Balanced and Performance through `net.hadess.PowerProfiles`.

Needs Pop!_OS with COSMIC and system76-power for the charge limit. The profile buttons work with system76-power or power-profiles-daemon, which share the same D-Bus name, and the battery readings work on any laptop.

## How it fits together

![How the Energy applet works](docs/architecture.png)

The applet reads the battery from the kernel on every poll: every 250 ms while the popup is open and every 5 s while it is closed. At most every 5 s it also checks whether a display is on, which builds the screen-on time. While the popup is open it re-reads the charge limit and power profile from system76-power every 2 s, so a change made elsewhere shows up, and the UPower charge history once a minute. The only things it changes are the charge limit and the power profile. It changes them when you click, and on its own in one case: when a "Top up to 100% once" finishes or is cancelled, it puts back the limit you had before, retrying every 2 s with the popup open and every 30 s with it closed until system76-power reads it back. Screen-on time and a pending top-up are saved in `~/.local/state/cosmic-applet-energy`, so a restart keeps them. The diagram source is [docs/architecture.html](docs/architecture.html).

## How the one-time top-up works

![How "Top up to 100% once" works](docs/top-up.png)

"Top up to 100% once" saves the limit you have now, sets the thresholds to 99/100 and charges to full. When the battery reports full, or you cancel, it writes your saved limit back and keeps retrying until system76-power reads it back, then forgets the top-up. The phase and the saved limit live in `~/.local/state/cosmic-applet-energy/top-up-pending`, written to a temp file and renamed so a crash can't leave half a file. If that file is ever damaged or unreadable, the applet restores your limit and never goes on charging to 100%. While any change is in flight the controls stay locked until the daemon reads it back, so a quick cancel can't act on old readings. The diagram source is [docs/top-up.html](docs/top-up.html).

## Install from a release

Each [release](https://github.com/chefn3ff/cosmic-applet-energy/releases/latest) has a `.deb`, an `.rpm`, a binary tarball and `checksums.txt`. They are built on Ubuntu 24.04, so they need glibc 2.39 or newer: Pop!_OS 24.04 and later.

```bash
sha256sum -c checksums.txt --ignore-missing
sudo apt install ./cosmic-applet-energy_*_amd64.deb
```

## Build and install from source

```bash
# System deps (once)
sudo apt install libxkbcommon-dev libwayland-dev libfontconfig-dev libfreetype-dev libexpat1-dev cmake pkgconf just

just            # release build
just test       # unit tests
just install    # per-user install under ~/.local, no sudo
just uninstall
```

Then add **Energy** to your panel via COSMIC Settings -> Desktop -> Panel -> Add applet.

## How the reading works

The applet reads `power_now` from the kernel power-supply interface in `/sys/class/power_supply/`. It aggregates every **system** battery the kernel reports as `type=Battery` that exposes a battery reading (`capacity`, `energy_now`, or `charge_now`), summing their energy and power. Peripheral batteries (stylus, headset, gamepad) are skipped: drivers mark them with `scope=Device` or name them `hid-<id>-battery-<n>`, and counting a 0% peripheral would drag the panel reading down. If a machine reports only peripheral batteries, the applet falls back to those instead of reporting nothing. If `power_now` is unavailable, it derives watts from `current_now * voltage_now`.

The Charging or Draining figure is battery charge/discharge power, not total system draw, and it reads `0W` when the battery is full or held at the limit. Time to full or time left shows `—` when there is nothing to count down. The applet polls every 250 ms while the popup is open and every 5 s while it is closed.

## Debugging / Logs

The applet logs to stderr using the `log` crate. Under COSMIC, stderr lands in the user journal:

```bash
# Live log stream (INFO and above)
journalctl --user -f | grep -i energy
```

When running from source, logs appear directly in the terminal. Default level is
`info`; use `cargo build --release && RUST_LOG=debug ./target/release/cosmic-applet-energy`
for verbose detail (per-poll readings, battery selection) or `RUST_LOG=warn` for
errors only.

## Requirements

- Pop!_OS 24.04+ with COSMIC desktop
- Rust toolchain (for source builds): `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`

## License

MIT
