//! Each stdin line as the HID actions that perform it.

use super::{
    events::Orientation,
    geometry::Geometry,
    input::{Button, Input, Key, Phase},
    keyboard::Layout,
};

/// `mainTouchscreen` report states (idevice's TOUCHSCREEN_STATE_*).
pub const CONTACT: u8 = 0xC2;
pub const RELEASE: u8 = 0x02;

/// HID Keyboard/Keypad usage of Left Shift.
pub const LEFT_SHIFT: u8 = 0xE1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// One touchscreen report at HID coordinates.
    Touch {
        state: u8,
        x: u16,
        y: u16,
    },
    /// A Consumer-page (0x0C) button going down or up.
    Button {
        usage: u16,
        down: bool,
    },
    /// A keyboard key going down or up.
    Key {
        usage: u8,
        down: bool,
    },
    Sleep {
        ms: u64,
    },
    /// RTCP picture-loss and full-intra requests to the device.
    RequestKeyframe,
}

/// Whether the input types on the keyboard, which needs an unlocked device.
pub fn uses_keyboard(input: &Input) -> bool {
    matches!(input, Input::Text(_) | Input::Key(_))
}

/// The actions that perform `input` on a picture of `geometry` with the interface in
/// `orientation`, typing with `layout`. The error is the `reason` of a
/// `mirror-input-error` event.
pub fn plan(
    input: &Input,
    geometry: Geometry,
    orientation: Orientation,
    layout: Layout,
) -> Result<Vec<Action>, String> {
    let to_hid = |point| {
        let (panel, point) = geometry.on_panel(orientation, point);
        panel.to_hid(point)
    };
    let touch = |state, point| {
        let (x, y) = to_hid(point);
        Action::Touch { state, x, y }
    };
    let press = |usage: u8| {
        [
            Action::Key { usage, down: true },
            Action::Key { usage, down: false },
        ]
    };
    Ok(match input {
        Input::Tap(at) => vec![
            touch(CONTACT, *at),
            Action::Sleep { ms: 50 },
            touch(RELEASE, *at),
        ],
        Input::Drag { from, to, ms } => {
            let (x1, y1) = to_hid(*from);
            let (x2, y2) = to_hid(*to);
            let steps = (ms / 16).max(1);
            let mut actions = Vec::new();
            for i in 0..steps {
                let t = i as f64 / steps as f64;
                let lerp = |a: u16, b: u16| (a as f64 + (b as f64 - a as f64) * t).round() as u16;
                actions.push(Action::Touch {
                    state: CONTACT,
                    x: lerp(x1, x2),
                    y: lerp(y1, y2),
                });
                actions.push(Action::Sleep { ms: ms / steps });
            }
            actions.push(Action::Touch {
                state: CONTACT,
                x: x2,
                y: y2,
            });
            actions.push(Action::Touch {
                state: RELEASE,
                x: x2,
                y: y2,
            });
            actions
        }
        Input::Touch { phase, at } => vec![touch(
            match phase {
                Phase::Down | Phase::Move => CONTACT,
                Phase::Up => RELEASE,
            },
            *at,
        )],
        Input::Button { button, hold_ms } => {
            let usage = match button {
                Button::Home => 0x40,
                Button::Lock => 0x30,
                Button::VolumeUp => 0xE9,
                Button::VolumeDown => 0xEA,
                Button::Siri => 0xCF,
            };
            vec![
                Action::Button { usage, down: true },
                Action::Sleep { ms: *hold_ms },
                Action::Button { usage, down: false },
            ]
        }
        Input::Text(text) => {
            let strokes = layout
                .strokes(text)
                .map_err(|c| format!("the {} keyboard layout can't type {c:?}", layout.name()))?;
            let mut actions = Vec::new();
            for stroke in strokes {
                if stroke.shift {
                    actions.push(Action::Key {
                        usage: LEFT_SHIFT,
                        down: true,
                    });
                }
                actions.extend(press(stroke.usage));
                if stroke.shift {
                    actions.push(Action::Key {
                        usage: LEFT_SHIFT,
                        down: false,
                    });
                }
                actions.push(Action::Sleep { ms: 12 });
            }
            actions
        }
        Input::Key(key) => press(match key {
            Key::Return => 0x28,
            Key::Backspace => 0x2A,
            Key::Tab => 0x2B,
            Key::Escape => 0x29,
            Key::Right => 0x4F,
            Key::Left => 0x50,
            Key::Down => 0x51,
            Key::Up => 0x52,
        })
        .to_vec(),
        Input::Keyframe => vec![Action::RequestKeyframe],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mirror::input::Point;
    use Action as A;

    const PHONE: Geometry = Geometry {
        width: 1184,
        height: 2560,
    };

    fn run(input: Input) -> Result<Vec<Action>, String> {
        plan(&input, PHONE, Orientation::Portrait, Layout::Fr)
    }

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn a_tap_touches_holds_and_releases_at_the_hid_point() {
        assert_eq!(
            run(Input::Tap(p(592.0, 1280.0))),
            Ok(vec![
                A::Touch {
                    state: CONTACT,
                    x: 32768,
                    y: 32768
                },
                A::Sleep { ms: 50 },
                A::Touch {
                    state: RELEASE,
                    x: 32768,
                    y: 32768
                },
            ])
        );
    }

    #[test]
    fn touches_land_on_the_panel_whether_the_device_turned_the_video_or_not() {
        let turned = Geometry {
            width: 2560,
            height: 1184,
        };
        // The upright picture's top left corner, in the panel's video and in a turned one.
        for (geometry, at, orientation, x, y) in [
            (PHONE, p(1184.0, 0.0), Orientation::LandscapeRight, 65535, 0),
            (turned, p(0.0, 0.0), Orientation::LandscapeRight, 65535, 0),
            (PHONE, p(0.0, 2560.0), Orientation::LandscapeLeft, 0, 65535),
            (turned, p(0.0, 0.0), Orientation::LandscapeLeft, 0, 65535),
        ] {
            let phase = Phase::Down;
            assert_eq!(
                plan(
                    &Input::Touch { phase, at },
                    geometry,
                    orientation,
                    Layout::Fr
                ),
                Ok(vec![A::Touch {
                    state: CONTACT,
                    x,
                    y
                }]),
                "{geometry:?} {orientation:?}"
            );
        }
    }

    #[test]
    fn a_drag_moves_in_16_ms_steps_then_releases_at_the_end() {
        assert_eq!(
            run(Input::Drag {
                from: p(0.0, 0.0),
                to: p(1184.0, 2560.0),
                ms: 32
            }),
            Ok(vec![
                A::Touch {
                    state: CONTACT,
                    x: 0,
                    y: 0
                },
                A::Sleep { ms: 16 },
                A::Touch {
                    state: CONTACT,
                    x: 32768,
                    y: 32768
                },
                A::Sleep { ms: 16 },
                A::Touch {
                    state: CONTACT,
                    x: 65535,
                    y: 65535
                },
                A::Touch {
                    state: RELEASE,
                    x: 65535,
                    y: 65535
                },
            ])
        );
    }

    #[test]
    fn a_drag_shorter_than_a_step_still_moves() {
        assert_eq!(
            run(Input::Drag {
                from: p(0.0, 0.0),
                to: p(1184.0, 0.0),
                ms: 0
            }),
            Ok(vec![
                A::Touch {
                    state: CONTACT,
                    x: 0,
                    y: 0
                },
                A::Sleep { ms: 0 },
                A::Touch {
                    state: CONTACT,
                    x: 65535,
                    y: 0
                },
                A::Touch {
                    state: RELEASE,
                    x: 65535,
                    y: 0
                },
            ])
        );
    }

    #[test]
    fn raw_touches_are_one_report_each() {
        let at = p(1184.0, 0.0);
        assert_eq!(
            run(Input::Touch {
                phase: Phase::Down,
                at
            }),
            Ok(vec![A::Touch {
                state: CONTACT,
                x: 65535,
                y: 0
            }])
        );
        assert_eq!(
            run(Input::Touch {
                phase: Phase::Move,
                at
            }),
            Ok(vec![A::Touch {
                state: CONTACT,
                x: 65535,
                y: 0
            }])
        );
        assert_eq!(
            run(Input::Touch {
                phase: Phase::Up,
                at
            }),
            Ok(vec![A::Touch {
                state: RELEASE,
                x: 65535,
                y: 0
            }])
        );
    }

    #[test]
    fn buttons_press_for_their_hold_time() {
        // Usages verified on the iPhone in TASK-ba08 (home, lock) and idevice's tool.
        for (button, usage) in [
            (Button::Home, 0x40),
            (Button::Lock, 0x30),
            (Button::VolumeUp, 0xE9),
            (Button::VolumeDown, 0xEA),
            (Button::Siri, 0xCF),
        ] {
            assert_eq!(
                run(Input::Button {
                    button,
                    hold_ms: 75
                }),
                Ok(vec![
                    A::Button { usage, down: true },
                    A::Sleep { ms: 75 },
                    A::Button { usage, down: false },
                ]),
                "{button:?}"
            );
        }
    }

    #[test]
    fn keys_press_and_release() {
        for (key, usage) in [
            (Key::Return, 0x28),
            (Key::Backspace, 0x2A),
            (Key::Tab, 0x2B),
            (Key::Escape, 0x29),
            (Key::Right, 0x4F),
            (Key::Left, 0x50),
            (Key::Down, 0x51),
            (Key::Up, 0x52),
        ] {
            assert_eq!(
                run(Input::Key(key)),
                Ok(vec![
                    A::Key { usage, down: true },
                    A::Key { usage, down: false }
                ]),
                "{key:?}"
            );
        }
    }

    #[test]
    fn text_types_each_stroke_with_shift_when_needed() {
        // "a1" on French AZERTY: the US q key, then Shift + the US 1 key.
        assert_eq!(
            run(Input::Text("a1".into())),
            Ok(vec![
                A::Key {
                    usage: 0x14,
                    down: true
                },
                A::Key {
                    usage: 0x14,
                    down: false
                },
                A::Sleep { ms: 12 },
                A::Key {
                    usage: LEFT_SHIFT,
                    down: true
                },
                A::Key {
                    usage: 0x1E,
                    down: true
                },
                A::Key {
                    usage: 0x1E,
                    down: false
                },
                A::Key {
                    usage: LEFT_SHIFT,
                    down: false
                },
                A::Sleep { ms: 12 },
            ])
        );
    }

    #[test]
    fn text_the_layout_cannot_type_is_refused_whole() {
        assert_eq!(
            run(Input::Text("ok{".into())),
            Err("the fr keyboard layout can't type '{'".into())
        );
    }

    #[test]
    fn a_keyframe_request() {
        assert_eq!(run(Input::Keyframe), Ok(vec![A::RequestKeyframe]));
    }

    #[test]
    fn only_text_and_keys_use_the_keyboard() {
        assert!(uses_keyboard(&Input::Text("x".into())));
        assert!(uses_keyboard(&Input::Key(Key::Return)));
        assert!(!uses_keyboard(&Input::Tap(p(1.0, 1.0))));
        assert!(!uses_keyboard(&Input::Button {
            button: Button::Home,
            hold_ms: 80
        }));
        assert!(!uses_keyboard(&Input::Keyframe));
    }
}
