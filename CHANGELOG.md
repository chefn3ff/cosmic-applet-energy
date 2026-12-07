# Changelog

All notable changes to this fork are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

This project is a fork of
[AceMythos/cosmic-power-monitor](https://github.com/AceMythos/cosmic-power-monitor),
starting from its v0.2.2. Earlier history is in the upstream repository.

## [Unreleased]

### Changed

- README: a state diagram of the one-time top-up (`docs/top-up.png`) with
  how it fails safe, and the glibc 2.39 floor of the release packages.
- Both diagrams use a near-black background with a blue accent, so they
  read the same in GitHub's light and dark themes. Only the PNGs are kept in
  the repo; the README no longer links to the HTML diagram sources.

## [0.3.2] - 2026-12-05

### Fixed

- Release packages run on Pop!_OS 24.04 again. v0.3.1 was built on Ubuntu
  26.04 and needed glibc 2.43; releases now build on Ubuntu 24.04 (glibc 2.39).
- The popup is readable under a light COSMIC theme: it keeps a dark surface
  instead of taking the light theme's background behind its white text.
- Cancelling a top-up right after starting it no longer leaves the charger at
  99/100. The controls stay locked until the daemon reads back each change,
  and a threshold read that started before a change is ignored.
- A top-up puts back the limit that was set before it (for example 50/60)
  rather than always 70/80.
- State files are written to a temp file and renamed, so a crash can't leave
  them half-written, and a damaged or unreadable top-up file restores the
  limit instead of charging to 100%.
- After upgrading from v0.3.0, a pending top-up and the screen-on history move
  over from `~/.local/state/cosmic-applet-power`.

### Changed

- README: an architecture diagram (`docs/architecture.html`, `docs/architecture.png`),
  install steps for the release packages, the "Energy" name in the panel
  steps, the open and closed poll rates, when the applet writes on its own,
  and `libwayland-dev` in the build dependencies. The startup log says
  Energy.
- CI builds with `--locked` on Ubuntu 24.04, like the release.

## [0.3.1] - 2026-12-05

### Added

- GitHub Actions: CI checks formatting, clippy and the tests on every push,
  and a tagged release attaches a binary tarball, a `.deb`, an `.rpm` and
  checksums, with the changelog section as its notes.
- README badges for CI, the latest release and the license.

### Changed

- Renamed to `cosmic-applet-energy`: the crate, binary, packages, app ID
  (`io.github.chefn3ff.cosmic-applet-energy`) and GitHub repository. The
  applet shows as "Energy" in COSMIC Settings. The name clashes with no
  applet COSMIC ships (it owns `cosmic-applet-power` and
  `cosmic-applet-battery`). Saved screen-on history and top-up state now live
  in `~/.local/state/cosmic-applet-energy`.
- New README and metainfo screenshots, taken after almost a day of real use:
  battery history with drain and charge, screen-on time and Used (24h).

## [0.3.0] - 2026-12-05

### Added

- Popup header in the Omarchy style: an upright battery icon, the "Battery"
  title, an uppercase status line and the charge percentage in large type.
- Charge bar with a tick at the battery's charge limit, read from
  `charge_control_end_threshold`.
- Two-column stat grid: battery size, battery health, time to full or time
  left, and the charging or draining rate.
- `style.rs`, holding the flat monochrome palette (shared with the Ledger
  applet) and the monospace type in one place.
- `justfile` for building, testing and a per-user install under `~/.local`.
- BATTERY HISTORY: 24 hourly bars of the charge level from UPower, bright
  when the level moved and dim when it held, a tick under each hour spent
  charging, and the percent used over the last 24 hours.
- BATTERY SAVER: a "Charge to only 80%" toggle that sets system76-power's
  charge thresholds (70/80 on, 90/100 off).
- "Screen on (24h)" under the history graph: the applet records when any
  connected display is on (DRM `dpms`) and adds up the last 24 hours, kept
  in a plain-text file under `~/.local/state`. Until it has watched a full
  day the label names the span it covers, such as "Screen on (6h)".
- "Top up to 100% once" lifts the charge limit for one full charge (99/100,
  so charging starts from any level), then puts the 80% limit back. The
  top-up is a saved phase that the applet keeps matching against the
  daemon's real thresholds: a failed write, a late reply or a restart
  delays it but never drops it, and the limit only counts as restored once
  the daemon reads it back.
- POWER PROFILE: Power-saver, Balanced and Performance buttons on
  `net.hadess.PowerProfiles`, kept in sync with changes made elsewhere.
- A failed charge-limit or profile change shows a message and leaves the
  controls on the real state.
- Sending the applet `SIGUSR1` toggles the popup, so scripts and screenshots
  can open it without a pointer.

### Changed

- Renamed to `cosmic-applet-power`, with app ID
  `io.github.chefn3ff.cosmic-applet-power`. The binary is
  `cosmic-ext-applet-power`, because COSMIC already ships a
  `cosmic-applet-power` binary for its session applet.
- The panel entry is now only a horizontal battery glyph that fills with the
  charge and shows a bolt while charging.
- With the popup closed the applet polls every 5 s instead of every 250 ms.
- The panel glyph is smaller, to match the size of the stock panel icons.
  Its charging bolt is drawn solid, so it stays legible at 10 px.
- Closer to the mockup: the status line is larger and bright, the
  charge-limit label is dim like the other labels, and Power-saver has a
  leaf icon instead of a gauge.
- The header percentage is a step smaller (32 px, was 40 px) and sits at the
  top of the row beside the title, as in the mockup.
- README and metainfo show the new popup and panel glyph.
- Time to full and the charging rate always show. While the battery holds at
  its limit they read "—" and "0W".
- Resources follow the `resources/app.*` layout.
- New app icon in the Ledger family: a dark tile with an off-white battery
  mark, plus a 16 px symbolic version. The fork's gradient logo is gone.

### Fixed

- Battery health now shows on drivers that report charge (µAh) instead of
  energy, such as `charge_full_design`.
- Time to full counts only up to the charge limit, so an 80% limit no longer
  doubles the estimate.
- With several batteries, a charging or draining battery now sets the status
  over one that is idle at its limit.
- The charge-limit tick is drawn only when every battery has the same limit.
- Opening the popup no longer briefly shows a reading older than the one it
  just fetched.
- The stat grid fits libcosmic's fixed 360 px popup width without wrapping.
- The metainfo no longer uses the deprecated `developer_name` tag.
- The popup background stays opaque under a transparent COSMIC theme, so
  windows behind it no longer show through the text.

### Removed

- Panel display modes (percent, watts, both), the panel icon toggle and the
  applet's config file.
- The 30-minute power trend, per-battery bars, temperature and cycle count.
- Flatpak manifest and sources script, the old 1.x screenshots, and the
  Polish and Portuguese translations.

[Unreleased]: https://github.com/chefn3ff/cosmic-applet-energy/compare/v0.3.2...HEAD
[0.3.2]: https://github.com/chefn3ff/cosmic-applet-energy/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/chefn3ff/cosmic-applet-energy/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/chefn3ff/cosmic-applet-energy/compare/b30c1f4...v0.3.0
