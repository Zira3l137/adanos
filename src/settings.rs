//! The dialogs: how Adanos looks, and what a game is opened with.

use adanos_content::Codepage;
use gpui_kit::AppContext as _;
use gpui_kit::Context;
use gpui_kit::Entity;
use gpui_kit::IntoElement;
use gpui_kit::ParentElement as _;
use gpui_kit::Render;
use gpui_kit::Styled as _;
use gpui_kit::WeakEntity;
use gpui_kit::Window;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::form::Field;
use gpui_kit::component::form::Form;
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::div;
use gpui_kit::prelude::FluentBuilder as _;

use crate::appearance;
use crate::browser::Browser;
use crate::prefs::Material;
use crate::prefs::Prefs;
use crate::prefs::ThemeChoice;
use crate::workspace::Workspace;

/// The app's appearance. It applies each change at once, so the choice can be seen while it is
/// made, and saves it.
pub struct AppearanceForm;

impl Render for AppearanceForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let (theme, material) = {
            let prefs = cx.global::<Prefs>();
            (prefs.theme, prefs.material)
        };
        Form::new()
            .child(
                Field::new().label("Theme").child(
                    RadioGroup::horizontal("theme")
                        .children(["System", "Light", "Dark"])
                        .selected_index(position(&ThemeChoice::ALL, theme))
                        .on_change(cx.listener(|_, ix: &usize, window, cx| {
                            appearance::change(window, cx, |prefs| {
                                prefs.theme = ThemeChoice::ALL[*ix];
                            });
                            cx.notify();
                        })),
                ),
            )
            .when(appearance::mica_supported(), |form| {
                form.child(
                    Field::new()
                        .label("Window material")
                        .description(
                            "Mica tints the window with the desktop's wallpaper; Mica Alt tints \
                             it more strongly.",
                        )
                        .child(
                            RadioGroup::horizontal("material")
                                .children(["Solid", "Mica", "Mica Alt"])
                                .selected_index(position(&Material::ALL, material))
                                .on_change(cx.listener(|_, ix: &usize, window, cx| {
                                    appearance::change(window, cx, |prefs| {
                                        prefs.material = Material::ALL[*ix];
                                    });
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(cfg!(windows) && !appearance::mica_supported(), |form| {
                form.child(
                    Field::new().label_indent(false).child(
                        div().text_xs().text_color(muted).child(
                            "The Mica window materials need Windows 11, version 22H2 or later.",
                        ),
                    ),
                )
            })
    }
}

pub fn open_appearance(window: &mut Window, cx: &mut gpui_kit::App) {
    let form = cx.new(|_| AppearanceForm);
    window.open_dialog(cx, move |dialog, _, cx| {
        let dialog = dialog.bg(appearance::dialog_fill(cx));
        dialog.title("Appearance").w(gpui_kit::px(440.)).child(form.clone()).footer(
            DialogFooter::new().child(Button::new("done").primary().label("Done").on_click(
                |_, window, cx| {
                    window.close_dialog(cx);
                },
            )),
        )
    });
}

/// What the open game is opened with: a mod, and the code page its texts are read in.
pub struct GameForm {
    /// `None` for the game without a mod, then each mod's id and title.
    mods: Vec<(Option<String>, String)>,
    mod_choice: usize,
    detected: Codepage,
    /// `None` for the code page found in the texts.
    codepage_choice: Option<Codepage>,
}

impl GameForm {
    fn codepage_index(&self) -> usize {
        match self.codepage_choice {
            None => 0,
            Some(codepage) => 1 + position(&Codepage::ALL, codepage).unwrap_or(0),
        }
    }
}

impl Render for GameForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let mut codepages = vec![format!("As found: {}", self.detected)];
        codepages.extend(Codepage::ALL.iter().map(ToString::to_string));
        Form::new()
            .child(
                Field::new()
                    .label("Mod")
                    .description(
                        "The mods GothicStarter lists. A mod's archives go on top of the game's, \
                         and the newest file wins, as in the game.",
                    )
                    .child(
                        RadioGroup::vertical("mod")
                            .children(self.mods.iter().map(|(_, title)| title.clone()))
                            .selected_index(Some(self.mod_choice))
                            .on_change(cx.listener(|this, ix: &usize, _, cx| {
                                this.mod_choice = *ix;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                Field::new()
                    .label("Texts")
                    .description(
                        "The code page the game was localised in. It is found from the texts; \
                         a mixed translation may need another.",
                    )
                    .child(
                        RadioGroup::vertical("codepage")
                            .children(codepages)
                            .selected_index(Some(self.codepage_index()))
                            .on_change(cx.listener(|this, ix: &usize, _, cx| {
                                this.codepage_choice = ix.checked_sub(1).map(|i| Codepage::ALL[i]);
                                cx.notify();
                            })),
                    ),
            )
            .when(self.mods.len() == 1, |form| {
                form.child(Field::new().label_indent(false).child(
                    div().text_xs().text_color(muted).child(
                        "No mods: GothicStarter's .ini files in System name none. Archives in \
                         Data are always on, as in the game.",
                    ),
                ))
            })
    }
}

/// Opens the dialog for the game `browser` shows. Applying it reloads the game when the mod
/// changes, and only redraws the texts when the code page does.
pub fn open_game(
    browser: Entity<Browser>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    let (form, current_mod) = {
        let b = browser.read(cx);
        let mut mods = vec![(None, "None: the game as it is".to_owned())];
        mods.extend(b.game.mods.iter().map(|m| (Some(m.id.clone()), m.title.clone())));
        let mod_choice = mods.iter().position(|(id, _)| *id == b.with_mod).unwrap_or_default();
        let form = GameForm {
            mods,
            mod_choice,
            detected: b.content().detected,
            codepage_choice: b.codepage_choice,
        };
        (form, b.with_mod.clone())
    };
    let form = cx.new(|_| form);
    window.open_dialog(cx, move |dialog, _, cx| {
        let dialog = dialog.bg(appearance::dialog_fill(cx));
        let (form, browser, workspace, current_mod) =
            (form.clone(), browser.clone(), workspace.clone(), current_mod.clone());
        dialog.title("Game").w(gpui_kit::px(480.)).child(form.clone()).footer(
            DialogFooter::new()
                .child(Button::new("cancel").label("Cancel").on_click(|_, window, cx| {
                    window.close_dialog(cx);
                }))
                .child(Button::new("apply").primary().label("Apply").on_click(
                    move |_, window, cx| {
                        let (with_mod, codepage) = {
                            let form = form.read(cx);
                            (form.mods[form.mod_choice].0.clone(), form.codepage_choice)
                        };
                        window.close_dialog(cx);
                        if with_mod != current_mod {
                            let path = browser.read(cx).game.root.clone();
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.open_game(path, with_mod, codepage, window, cx)
                            });
                        } else {
                            browser.update(cx, |browser, cx| browser.set_codepage(codepage, cx));
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.remember_open(cx);
                            });
                        }
                    },
                )),
        )
    });
}

fn position<T: PartialEq>(all: &[T], current: T) -> Option<usize> {
    all.iter().position(|item| *item == current)
}
