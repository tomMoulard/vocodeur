# Vocodeur

[![Check](https://github.com/tomMoulard/vocodeur/actions/workflows/check.yml/badge.svg)](https://github.com/tomMoulard/vocodeur/actions/workflows/check.yml)

Vocodeur changes your voice live during a meeting on macOS. It reads your microphone, applies effects, and sends the result to a virtual microphone that you select in Google Meet.

```
microphone -> effects + sound effects -> BlackHole 2ch (virtual microphone) -> meeting
                                      -> your headphones (optional)
```

## Install

1. Install the virtual microphone: `brew install blackhole-2ch`. The installer asks for your password.
2. If `BlackHole 2ch` does not appear in the sound settings, restart the Mac.
3. Build, install and start the application: `make install`. It goes to `/Applications`.
4. When macOS asks, allow the microphone.

You can also start it from a terminal with `make run`. In this case, macOS gives the microphone permission to the terminal application.

## Use it in Google Meet

1. Open the Meet settings and select the Audio page.
2. As the microphone, select `BlackHole 2ch`.
3. Turn off noise cancellation. It removes sound effects and damages transformed voices.

Keep your real microphone as the default input in the macOS sound settings. If you use speakers, your microphone also records the sound effects, so use headphones.

## When the microphone is on

Vocodeur opens your real microphone only while an application records from the virtual microphone, or while "Hear my voice" is on. At all other times the microphone is closed, and the macOS microphone indicator is off. When the application stops, Vocodeur closes the microphone after about 2 seconds. This needs macOS 14.2 or later. On an older version, the microphone stays open.

Google Meet can keep the microphone open during the complete call, also when you are muted.

## Keys

An effect is on while you hold its key. If you hold several keys, the effects chain in the order of the configuration file. To keep an effect on, click it in the menu bar icon.

| Effect   | Key        | Effect    | Key        |
| :------- | :--------- | :-------- | :--------- |
| Autotune | ctrl+alt+1 | Ghost     | ctrl+alt+6 |
| Chipmunk | ctrl+alt+2 | Robot     | ctrl+alt+7 |
| Demonic  | ctrl+alt+3 | Vocodeur  | ctrl+alt+8 |
| Monster  | ctrl+alt+4 | Normalize | ctrl+alt+9 |
| Alien    | ctrl+alt+5 | Reverb    | ctrl+alt+0 |

| Sound effect | Key              |
| :----------- | :--------------- |
| Airhorn      | ctrl+alt+shift+1 |
| Sad trombone | ctrl+alt+shift+2 |
| Rimshot      | ctrl+alt+shift+3 |
| Crickets     | ctrl+alt+shift+4 |
| Ding         | ctrl+alt+shift+5 |

Echo and Telephone have no key. Click them in the menu.

## Configuration

The first start creates `~/.config/vocodeur/config.toml`. The comments in this file explain every field. You can change devices, keys, effects, sounds and what you hear. Then select "Reload configuration" in the menu. If the file has a mistake, the menu shows it and the old configuration stays active.

An effect is a chain of blocks:

```toml
[[effect]]
name = "Giant in a cave"
key = "ctrl+alt+G"
chain = [
  { type = "pitch", semitones = -7, formant = -6 },
  { type = "reverb", size = 0.9, mix = 0.4 },
]
```

To start Vocodeur when you log in, set `start_at_login = true` in the `[app]` section, then reload the configuration.

## Commands

| Command                                             | Result                                                            |
| :-------------------------------------------------- | :---------------------------------------------------------------- |
| `vocodeur`                                          | Starts the menu bar application                                   |
| `vocodeur devices`                                  | Lists the audio devices                                           |
| `vocodeur check`                                    | Reads the configuration and reports mistakes                      |
| `vocodeur render -e robot -e reverb in.wav out.wav` | Applies effects to a file, so you can hear them without a meeting |

## Code

| File            | Content                                                             |
| :-------------- | :------------------------------------------------------------------ |
| `src/dsp/`      | The effect blocks. `pitch.rs` holds pitch shift, autotune and robot |
| `src/engine.rs` | The mixer: active effects, sound effects, monitor                   |
| `src/link.rs`   | Moves audio between two devices with different clocks               |
| `src/audio.rs`  | Devices and streams                                                 |
| `src/usage.rs`  | Finds who records the virtual microphone                            |
| `src/login.rs`  | Start at login                                                      |
| `src/controller.rs`| Decisions: active effects, open devices, menu content               |
| `src/app.rs`    | Connects the controller to macOS: icon, menu, keys                  |
| `src/config.rs` | Configuration structure and validation                              |

Before a commit, run `make check`. It fails if the tests cover less than 95% of the lines. This needs `brew install cargo-llvm-cov llvm`. To see all the targets, run `make`.

## License

[MIT](LICENSE)
