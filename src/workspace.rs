//! The window: a welcome screen to pick a game folder, then the game's content and its saves,
//! and the title bar's controls.

use std::path::Path;
use std::path::PathBuf;

use adanos_content::Codepage;
use adanos_content::Content;
use adanos_content::Files;
use adanos_content::Game;
use gpui_kit::AppContext as _;
use gpui_kit::Context;
use gpui_kit::Entity;
use gpui_kit::ExternalPaths;
use gpui_kit::FocusHandle;
use gpui_kit::InteractiveElement as _;
use gpui_kit::IntoElement;
use gpui_kit::ParentElement as _;
use gpui_kit::PathPromptOptions;
use gpui_kit::Render;
use gpui_kit::SharedString;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::Styled as _;
use gpui_kit::Subscription;
use gpui_kit::Task;
use gpui_kit::Window;
use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Icon;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::TitleBar;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::h_flex;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tab::Tab;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::v_flex;
use gpui_kit::div;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::px;

use crate::actions::*;
use crate::browser::Browser;
use crate::conflicts::Conflicts;
use crate::prefs::Prefs;
use crate::prefs::Recent;
use crate::prefs::ThemeChoice;
use crate::saves::OpenEntry;
use crate::saves::Saves;
use crate::translator::Translator;

/// What the window starts with.
pub enum Startup {
    Welcome,
    Open { path: PathBuf, with_mod: Option<String> },
}

enum State {
    Welcome,
    Loading { name: SharedString },
    Failed { path: PathBuf, error: SharedString },
    Open(Entity<Browser>),
}

/// What an open game shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Content,
    Saves,
    Translation,
    Conflicts,
}

const VIEWS: [(View, &str); 4] = [
    (View::Content, "Content"),
    (View::Saves, "Saves"),
    (View::Translation, "Translation"),
    (View::Conflicts, "Conflicts"),
];

/// A game whose scripts have run, ready to browse.
struct Loaded {
    game: Game,
    with_mod: Option<String>,
    codepage: Option<Codepage>,
    files: Files,
    content: Content,
}

pub struct Workspace {
    state: State,
    view: View,
    /// Made the first time the saves are shown, since it looks through the saves folder.
    saves: Option<Entity<Saves>>,
    /// Made the first time the translation is shown, since it reads the texts again.
    translator: Option<Entity<Translator>>,
    /// Made the first time the conflicts are shown, since it reads every archive's catalog.
    conflicts: Option<Entity<Conflicts>>,
    focus: FocusHandle,
    _loading: Option<Task<()>>,
    _saves: Option<Subscription>,
    _conflicts: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(startup: Startup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let workspace = Self {
            state: State::Welcome,
            view: View::Content,
            saves: None,
            translator: None,
            conflicts: None,
            focus: cx.focus_handle(),
            _loading: None,
            _saves: None,
            _conflicts: None,
            // GPUI resets the window's dark frame when the system's appearance changes, and a
            // theme that follows the system changes with it.
            _subscriptions: vec![cx.observe_window_appearance(window, |_, window, cx| {
                crate::appearance::apply(window, cx);
            })],
        };
        window.focus(&workspace.focus, cx);
        window.set_window_title("Adanos");
        if let Startup::Open { path, with_mod } = startup {
            let entity = cx.entity();
            window.defer(cx, move |window, cx| {
                entity.update(cx, |this, cx| {
                    let codepage = remembered_codepage(&path, cx);
                    this.open_game(path, with_mod, codepage, window, cx)
                });
            });
        }
        workspace
    }

    /// Opens a game folder, with a mod and a code page, reading and running its scripts in the
    /// background.
    pub fn open_game(
        &mut self,
        path: PathBuf,
        with_mod: Option<String>,
        codepage: Option<Codepage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name: SharedString = folder_name(&path).into();
        self.state = State::Loading { name: name.clone() };
        self.view = View::Content;
        self.saves = None;
        self._saves = None;
        self.translator = None;
        self.conflicts = None;
        self._conflicts = None;
        window.set_window_title(&format!("{name} — Adanos"));
        cx.notify();
        let failed_path = path.clone();
        let loading = cx.background_spawn(async move { load(path, with_mod, codepage) });
        self._loading = Some(cx.spawn_in(window, async move |this, cx| {
            let loaded = loading.await;
            let _ = this.update_in(cx, |this, window, cx| match loaded {
                Ok(loaded) => this.show(loaded, window, cx),
                Err(error) => {
                    this.state = State::Failed { path: failed_path, error: error.into() };
                    window.set_window_title("Adanos");
                    cx.notify();
                }
            });
        }));
    }

    fn show(&mut self, loaded: Loaded, window: &mut Window, cx: &mut Context<Self>) {
        let Loaded { game, with_mod, codepage, files, content } = loaded;
        let browser =
            cx.new(|cx| Browser::new(game, with_mod, codepage, files, content, window, cx));
        window.set_window_title(&format!("{} — Adanos", browser.read(cx).title()));
        let focus = browser.read(cx).focus.clone();
        window.focus(&focus, cx);
        self.state = State::Open(browser);
        self.remember_open(cx);
        cx.notify();
    }

    /// Puts the open game first among the recent ones, with what it is opened with.
    pub fn remember_open(&mut self, cx: &mut Context<Self>) {
        let State::Open(browser) = &self.state else { return };
        let recent = {
            let browser = browser.read(cx);
            Recent {
                path: browser.game.root.clone(),
                r#mod: browser.with_mod.clone(),
                codepage: browser.codepage_choice.map(|c| c.id().to_owned()),
            }
        };
        cx.global_mut::<Prefs>().remember(recent);
        if let Err(error) = cx.global::<Prefs>().save() {
            eprintln!("adanos: the settings were not saved: {error}");
        }
    }

    fn open_recent(&mut self, recent: Recent, window: &mut Window, cx: &mut Context<Self>) {
        let codepage = recent.codepage.as_deref().and_then(Codepage::from_id);
        self.open_game(recent.path, recent.r#mod, codepage, window, cx);
    }

    fn prompt_open(&mut self, _: &OpenGame, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = prompt.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    let codepage = remembered_codepage(&path, cx);
                    let with_mod = remembered_mod(&path, cx);
                    this.open_game(path, with_mod, codepage, window, cx)
                });
            }
        })
        .detach();
    }

    fn reload(&mut self, _: &ReloadGame, window: &mut Window, cx: &mut Context<Self>) {
        let (path, with_mod, codepage) = match &self.state {
            State::Open(browser) => {
                let b = browser.read(cx);
                (b.game.root.clone(), b.with_mod.clone(), b.codepage_choice)
            }
            State::Failed { path, .. } => {
                (path.clone(), remembered_mod(path, cx), remembered_codepage(path, cx))
            }
            _ => return,
        };
        self.open_game(path, with_mod, codepage, window, cx);
    }

    fn game_settings(&mut self, _: &GameSettings, window: &mut Window, cx: &mut Context<Self>) {
        if let State::Open(browser) = &self.state {
            let this = cx.entity().downgrade();
            crate::settings::open_game(browser.clone(), this, window, cx);
        }
    }

    fn set_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let State::Open(browser) = &self.state else { return };
        let focus = match view {
            View::Content => browser.read(cx).focus.clone(),
            View::Saves => {
                let browser = browser.clone();
                let saves = self.saves.get_or_insert_with(|| cx.new(|cx| Saves::new(browser, cx)));
                let saves = saves.clone();
                if self._saves.is_none() {
                    self._saves = Some(cx.subscribe_in(
                        &saves,
                        window,
                        |this, _, event: &OpenEntry, window, cx| this.reveal(event.0, window, cx),
                    ));
                }
                saves.read(cx).focus.clone()
            }
            View::Translation => {
                let browser = browser.clone();
                let translator = (self.translator)
                    .get_or_insert_with(|| cx.new(|cx| Translator::new(browser, window, cx)));
                translator.read(cx).focus.clone()
            }
            View::Conflicts => {
                let browser = browser.clone();
                let conflicts = (self.conflicts)
                    .get_or_insert_with(|| cx.new(|cx| Conflicts::new(browser, window, cx)))
                    .clone();
                if self._conflicts.is_none() {
                    self._conflicts = Some(cx.subscribe_in(
                        &conflicts,
                        window,
                        |this, _, event: &OpenEntry, window, cx| this.reveal(event.0, window, cx),
                    ));
                }
                conflicts.read(cx).focus.clone()
            }
        };
        self.view = view;
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Shows an instance in the content browser.
    fn reveal(&mut self, entry: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.set_view(View::Content, window, cx);
        if let State::Open(browser) = &self.state {
            browser.update(cx, |browser, cx| browser.navigate(entry, window, cx));
        }
    }

    fn quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    fn toggle_theme(&mut self, _: &ToggleTheme, window: &mut Window, cx: &mut Context<Self>) {
        let theme = if cx.theme().is_dark() { ThemeChoice::Light } else { ThemeChoice::Dark };
        crate::appearance::change(window, cx, |prefs| prefs.theme = theme);
    }

    /// A dropped folder opens as a game.
    fn drop_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = paths.paths().iter().find(|p| p.is_dir()).cloned() else {
            let note = Notification::warning("Drop a game folder, the one holding Data and _work.");
            window.push_notification(note, cx);
            return;
        };
        let codepage = remembered_codepage(&path, cx);
        let with_mod = remembered_mod(&path, cx);
        self.open_game(path, with_mod, codepage, window, cx);
    }

    fn render_title(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let open = matches!(self.state, State::Open(_));
        let title = match &self.state {
            State::Open(browser) => browser.read(cx).title(),
            State::Loading { name } => name.to_string(),
            _ => String::new(),
        };
        h_flex()
            .id("title")
            .size_full()
            .min_w_0()
            .pr_2()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(Icon::new(IconName::BookOpen).small().text_color(theme.primary))
                    .child(div().text_sm().font_semibold().child("Adanos")),
            )
            .when(!title.is_empty(), |this| {
                this.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(title),
                )
            })
            .when(open, |this| {
                let selected = VIEWS.iter().position(|(v, _)| *v == self.view).unwrap_or(0);
                this.child(
                    h_flex().pl_4().occlude().child(
                        TabBar::new("view")
                            .segmented()
                            .small()
                            .selected_index(selected)
                            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                                this.set_view(VIEWS[*ix].0, window, cx)
                            }))
                            .children(VIEWS.iter().map(|(_, label)| Tab::new().label(*label))),
                    ),
                )
            })
            .child(div().flex_1())
            // On Windows the title bar is a caption, and when a button takes the press on a
            // caption, Windows never sends the release. Occluding the controls leaves them out of
            // the caption, and they get ordinary clicks.
            .child(
                h_flex()
                    .gap_2()
                    .occlude()
                    .child(
                        Button::new("open")
                            .ghost()
                            .small()
                            .icon(IconName::FolderOpen)
                            .tooltip_with_action("Open a game…", &OpenGame, Some(WORKSPACE))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prompt_open(&OpenGame, window, cx)
                            })),
                    )
                    .when(open, |this| {
                        this.child(
                            Button::new("reload")
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .tooltip_with_action("Reload", &ReloadGame, Some(WORKSPACE))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reload(&ReloadGame, window, cx)
                                })),
                        )
                        .child(
                            Button::new("game")
                                .ghost()
                                .small()
                                .icon(IconName::Settings)
                                .tooltip("Mod and texts…")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.game_settings(&GameSettings, window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("appearance")
                            .ghost()
                            .small()
                            .icon(IconName::Palette)
                            .tooltip("Appearance…")
                            .on_click(|_, window, cx| crate::settings::open_appearance(window, cx)),
                    )
                    .child(
                        Button::new("theme")
                            .ghost()
                            .small()
                            .icon(if dark { IconName::Sun } else { IconName::Moon })
                            .tooltip(if dark { "Light theme" } else { "Dark theme" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_theme(&ToggleTheme, window, cx)
                            })),
                    ),
            )
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let recent = cx.global::<Prefs>().recent.clone();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_6()
            .child(
                v_flex()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .w(px(480.))
                    .h(px(240.))
                    .rounded(theme.radius_lg)
                    .border_2()
                    .border_dashed()
                    .border_color(theme.border)
                    .child(Icon::new(IconName::BookOpen).size(px(48.)).text_color(theme.primary))
                    .child(div().text_lg().font_semibold().child("Drop a Gothic folder here"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("The one holding Data and _work, of Gothic, Gothic II or a mod"),
                    )
                    .child(
                        Button::new("open-welcome")
                            .primary()
                            .icon(IconName::FolderOpen)
                            .label("Open a game…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prompt_open(&OpenGame, window, cx)
                            })),
                    ),
            )
            .when(!recent.is_empty(), |this| {
                this.child(
                    v_flex()
                        .w(px(480.))
                        .gap_1()
                        .child(
                            div()
                                .px_2()
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.muted_foreground)
                                .child("Recent"),
                        )
                        .children(recent.into_iter().enumerate().map(|(ix, game)| {
                            let name = folder_name(&game.path);
                            let mut detail = game.path.display().to_string();
                            if let Some(m) = &game.r#mod {
                                detail = format!("{m} · {detail}");
                            }
                            v_flex()
                                .id(("recent", ix))
                                .px_2()
                                .py_1()
                                .rounded(theme.radius)
                                .hover(|this| this.bg(theme.list_hover))
                                .child(div().text_sm().child(name))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(detail),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_recent(game.clone(), window, cx)
                                }))
                        })),
                )
            })
    }

    fn render_loading(&self, name: &SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(Spinner::new().large())
            .child(div().text_sm().child(format!("Running {name}'s scripts…")))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Every instance's code runs once, as when a new game starts"),
            )
    }

    fn render_failed(
        &self,
        path: &Path,
        error: &SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(Icon::new(IconName::CircleAlert).size(px(40.)).text_color(theme.danger))
            .child(
                div().text_lg().font_semibold().child(format!("Cannot open {}", folder_name(path))),
            )
            .child(
                div()
                    .max_w(px(560.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(error.clone()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("retry").label("Try again").on_click(
                        cx.listener(|this, _, window, cx| this.reload(&ReloadGame, window, cx)),
                    ))
                    .child(
                        Button::new("other")
                            .primary()
                            .icon(IconName::FolderOpen)
                            .label("Open another…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prompt_open(&OpenGame, window, cx)
                            })),
                    ),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (background, foreground) = (theme.background, theme.foreground);
        let body = match &self.state {
            State::Welcome => self.render_welcome(cx).into_any_element(),
            State::Loading { name } => self.render_loading(&name.clone(), cx).into_any_element(),
            State::Failed { path, error } => {
                self.render_failed(&path.clone(), &error.clone(), cx).into_any_element()
            }
            State::Open(browser) => {
                let view = match self.view {
                    View::Saves => self.saves.clone().map(|e| e.into_any_element()),
                    View::Translation => self.translator.clone().map(|e| e.into_any_element()),
                    View::Conflicts => self.conflicts.clone().map(|e| e.into_any_element()),
                    View::Content => None,
                };
                view.unwrap_or_else(|| browser.clone().into_any_element())
            }
        };
        v_flex()
            .id("workspace")
            .key_context(WORKSPACE)
            .track_focus(&self.focus)
            .size_full()
            .bg(background)
            .text_color(foreground)
            .on_action(cx.listener(Self::prompt_open))
            .on_action(cx.listener(Self::reload))
            .on_action(cx.listener(Self::game_settings))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::toggle_theme))
            .on_action(cx.listener(|this, _: &ShowContent, window, cx| {
                this.set_view(View::Content, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ShowSaves, window, cx| {
                    this.set_view(View::Saves, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ShowTranslation, window, cx| {
                this.set_view(View::Translation, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowConflicts, window, cx| {
                this.set_view(View::Conflicts, window, cx)
            }))
            .drag_over::<ExternalPaths>(|style, _, _, cx| {
                style.bg(cx.theme().drop_target.opacity(0.35))
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.drop_paths(paths, window, cx)
            }))
            .child(TitleBar::new().child(self.render_title(cx)))
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// Mounts the game and runs its scripts. Runs off the window's thread: a large mod's scripts take
/// seconds.
fn load(
    path: PathBuf,
    with_mod: Option<String>,
    codepage: Option<Codepage>,
) -> Result<Loaded, String> {
    let game = Game::open(&path).map_err(|e| e.report())?;
    let chosen = match &with_mod {
        Some(id) => Some(game.find_mod(id).ok_or_else(|| format!("The game has no mod “{id}”."))?),
        None => None,
    };
    if let Some(m) = chosen
        && !m.missing.is_empty()
    {
        return Err(format!("{} misses archives: {}", m.title, m.missing.join(", ")));
    }
    let files = game.mount(chosen).map_err(|e| e.report())?;
    let content = Content::load(&files, codepage).map_err(|e| e.report())?;
    let with_mod = chosen.map(|m| m.id.clone());
    Ok(Loaded { game, with_mod, codepage, files, content })
}

fn folder_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

fn remembered_codepage(path: &Path, cx: &gpui_kit::App) -> Option<Codepage> {
    let recent = cx.global::<Prefs>().recent_for(path)?;
    recent.codepage.as_deref().and_then(Codepage::from_id)
}

fn remembered_mod(path: &Path, cx: &gpui_kit::App) -> Option<String> {
    cx.global::<Prefs>().recent_for(path)?.r#mod.clone()
}
