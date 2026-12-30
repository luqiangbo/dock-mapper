//! Standalone layout check. Never opens the application database or registers hotkeys.
use app_ui::{
    components::{
        antd::{card::Card, number_stepper::NumberStepper, segmented::Segmented},
        hotkey_picker::HotkeyPicker,
    },
    themes::{apply_appearance, tokens::form_size},
};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    color_picker::{ColorPicker, ColorPickerState},
    h_flex,
    input::{Input, InputState},
    select::{Select, SelectState},
    v_flex,
};
use gpui_kit::gpui::*;
use std::{cell::RefCell, rc::Rc, time::Duration};
use storage::config::{AppearanceOverrides, UiDensity};

type Heights = Rc<RefCell<[[f32; 7]; 6]>>;
struct Probe {
    input: Entity<InputState>,
    select: Entity<SelectState<Vec<&'static str>>>,
    hotkey: Entity<HotkeyPicker>,
    color: Entity<ColorPickerState>,
    heights: Heights,
    target: Rc<std::cell::Cell<Point<Pixels>>>,
    clicks: Rc<std::cell::Cell<usize>>,
    phase: usize,
    waiting: bool,
}

fn apply(phase: usize, cx: &mut App) {
    let prefs = AppearanceOverrides {
        density: [UiDensity::Compact, UiDensity::Standard, UiDensity::Spacious][phase % 3],
        radius: Some([0, 4, 8, 12, 6, 8][phase]),
        accent: Some("#8040FF".into()),
    };
    apply_appearance(
        if phase < 3 { "light" } else { "dark" },
        "Default Light",
        "Default Dark",
        "Microsoft YaHei UI",
        &prefs,
        cx,
    );
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.phase;
        let size = form_size(cx);
        let heights = self.heights.clone();
        let view = cx.entity().clone();
        let target = self.target.clone();
        let clicks = self.clicks.clone();
        window.on_next_frame(move |window, cx| {
            if heights.borrow()[phase].contains(&0.) {
                return;
            }
            if view.read(cx).phase != phase || view.read(cx).waiting {
                return;
            }
            let position = target.get();
            let button = MouseButton::Left;
            let modifiers = Modifiers::default();
            let before = clicks.get();
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position,
                    button,
                    modifiers,
                    click_count: 1,
                }),
                cx,
            );
            assert_eq!(clicks.get(), before + 1);
            window.blur(cx);
            window.focus_next(cx);
            view.update(cx, |this, _| this.waiting = true);
            window.on_next_frame(move |window, cx| {
                let keystroke = Keystroke::parse("enter").unwrap();
                window.dispatch_keystroke(keystroke.clone(), cx);
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
                assert_eq!(clicks.get(), before + 2, "Enter should trigger one change");
                println!(
                    "phase {phase} scale {} clicks {}",
                    window.scale_factor(),
                    clicks.get() - before
                );
                if phase == 5 {
                    cx.quit();
                    return;
                }
                view.update(cx, |this, cx| {
                    if this.phase == phase {
                        this.phase += 1;
                        this.waiting = false;
                        apply(this.phase, cx);
                        cx.notify();
                    }
                });
            });
        });
        window.request_animation_frame();
        let clicks = self.clicks.clone();
        let mut cells = [
            Button::new("test")
                .primary()
                .with_size(size)
                .label("应用")
                .into_any_element(),
            div()
                .w(px(120.))
                .child(Input::new(&self.input).with_size(size))
                .into_any_element(),
            div()
                .w(px(120.))
                .child(Select::new(&self.select).with_size(size))
                .into_any_element(),
            div()
                .w(px(360.))
                .child(self.hotkey.clone())
                .into_any_element(),
            NumberStepper::new("number", 4).into_any_element(),
            Segmented::new("mode")
                .options(["浅色", "深色", "自动"])
                .selected(1)
                .on_change(move |_, _, _| clicks.set(clicks.get() + 1))
                .into_any_element(),
            ColorPicker::new(&self.color)
                .with_size(app_ui::themes::tokens::swatch_size(size))
                .into_any_element(),
        ];
        cells.swap(0, 5);
        v_flex()
            .tab_group()
            .size_full()
            .bg(cx.theme().background)
            .p_4()
            .child(Card::new().title("外观组件对照").child(
                h_flex().flex_wrap().items_start().gap_2().children(
                    cells.into_iter().enumerate().map(|(index, cell)| {
                        let heights = self.heights.clone();
                        let target = self.target.clone();
                        div().relative().child(cell).child(
                            canvas(
                                move |bounds, _, _| {
                                    if index == 0 {
                                        target.set(point(
                                            bounds.origin.x + px(14.),
                                            bounds.origin.y + bounds.size.height * 0.5,
                                        ));
                                    }
                                    heights.borrow_mut()[phase][index] =
                                        f32::from(bounds.size.height);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0()
                            .size_full(),
                        )
                    }),
                ),
            ))
    }
}

fn main() {
    let heights = Rc::new(RefCell::new([[0.; 7]; 6]));
    let results = heights.clone();
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        apply(0, cx);
        gpui_kit::open_window(
            WindowOptions {
                focus: false,
                ..Default::default()
            },
            cx,
            move |window, cx| {
                cx.new(|cx| Probe {
                    input: cx.new(|cx| InputState::new(window, cx).default_value("示例")),
                    select: cx.new(|cx| SelectState::new(vec!["默认", "自定义"], None, window, cx)),
                    hotkey: cx.new(|cx| HotkeyPicker::new("Ctrl+1", "Ctrl+1", window, cx)),
                    color: cx.new(|cx| ColorPickerState::new(window, cx)),
                    phase: 0,
                    waiting: false,
                    target: Default::default(),
                    clicks: Default::default(),
                    heights,
                })
            },
        )
        .detach();
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_secs(10))
                .await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    for row in results.borrow().iter() {
        println!("{row:?}");
    }
    for row in results.borrow().iter() {
        assert!(
            row.iter()
                .all(|h| *h > 0. && row.iter().all(|other| (h - other).abs() <= 1.)),
            "control height mismatch {row:?}"
        );
    }
}
