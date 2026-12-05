//! The translation tool: every text the player reads beside its translation, translated right
//! here or in any `.po` editor, and the translated archive written where the engine loads it.
//!
//! The translation lives in a `.po` file, saved a moment after each change: one Adanos keeps for
//! the game, or one opened or saved elsewhere, which it then keeps working in.

use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use adanos_content::Codepage;
use adanos_content::translation::Install;
use adanos_content::translation::Sources;
use adanos_content::translation::Text;
use adanos_content::translation::Translations;
use adanos_content::translation::to_po;
use adanos_content::translation::translate;
use gpui_kit::AnyElement;
use gpui_kit::App;
use gpui_kit::AppContext as _;
use gpui_kit::Context;
use gpui_kit::ElementId;
use gpui_kit::Entity;
use gpui_kit::FocusHandle;
use gpui_kit::InteractiveElement as _;
use gpui_kit::IntoElement;
use gpui_kit::ParentElement as _;
use gpui_kit::PathPromptOptions;
use gpui_kit::Render;
use gpui_kit::ScrollStrategy;
use gpui_kit::SharedString;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::Styled as _;
use gpui_kit::Subscription;
use gpui_kit::Task;
use gpui_kit::UniformListScrollHandle;
use gpui_kit::Window;
use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::Icon;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::form::Field;
use gpui_kit::component::form::Form;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::Input;
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::input::InputState;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::input::TextareaState;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tab::Tab;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::v_flex;
use gpui_kit::div;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::px;
use gpui_kit::uniform_list;

use crate::appearance;
use crate::browser::Browser;
use crate::browser::grouped;
use crate::prefs::Prefs;
use crate::prefs::translation_key;
use crate::voice::Voices;

const ROW: f32 = 48.;
/// How long after the last change the file is saved.
const SAVE_AFTER: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Untranslated,
    Translated,
    Review,
    Unsure,
}

const FILTERS: [(Filter, &str); 5] = [
    (Filter::All, "All"),
    (Filter::Untranslated, "Not translated"),
    (Filter::Translated, "Translated"),
    (Filter::Review, "To review"),
    (Filter::Unsure, "Not sure"),
];

enum State {
    Loading,
    Failed(SharedString),
    Ready,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Saving {
    Saved,
    Pending,
    Failed,
}

pub struct Translator {
    browser: Entity<Browser>,
    state: State,
    sources: Option<Arc<Sources>>,
    texts: Arc<Vec<Text>>,
    /// Each text's original, context and translation in lower case, to search.
    lowered: Vec<String>,
    translations: Arc<Translations>,
    /// The `.po` file the translation is kept in.
    file: PathBuf,
    /// The game or mod's name and the code page the texts were read in, for the file's header.
    game: String,
    codepage: Codepage,
    saving: Saving,
    filter: Filter,
    /// How many texts each filter shows, without the search.
    counts: [usize; 5],
    search: Entity<InputState>,
    rows: Rc<Vec<usize>>,
    scroll: UniformListScrollHandle,
    /// The text being translated, by its index in `texts`.
    selected: Option<usize>,
    editor: Entity<TextareaState>,
    busy: bool,
    pub focus: FocusHandle,
    _task: Option<Task<()>>,
    _save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Translator {
    pub fn new(browser: Entity<Browser>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search texts"));
        let editor = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .submit_on_enter(true)
                .placeholder("Translation")
        });
        let mut subscriptions = vec![
            cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refilter(cx);
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
            }),
            cx.subscribe_in(&editor, window, |this, state, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => {
                        let text = state.read(cx).value().to_string();
                        this.edit(&text, cx);
                    }
                    InputEvent::PressEnter { secondary, shift: false } => {
                        this.step(1, *secondary, window, cx)
                    }
                    _ => {}
                }
            }),
        ];
        let file = translation_file(&browser, cx);
        let (game, codepage) = {
            let b = browser.read(cx);
            (b.with_mod.clone().unwrap_or_else(|| b.game.name()), b.content().codepage)
        };
        // The browser plays the voices, and says when one ends.
        subscriptions.push(cx.observe(&browser, |_, _, cx| cx.notify()));
        let mut translator = Self {
            browser,
            state: State::Loading,
            sources: None,
            texts: Arc::default(),
            lowered: Vec::new(),
            translations: Arc::default(),
            file,
            game,
            codepage,
            saving: Saving::Saved,
            filter: Filter::All,
            counts: [0; 5],
            search,
            rows: Rc::default(),
            scroll: UniformListScrollHandle::new(),
            selected: None,
            editor,
            busy: false,
            focus: cx.focus_handle(),
            _task: None,
            _save: None,
            _subscriptions: subscriptions,
        };
        translator.load(window, cx);
        translator
    }

    /// Reads the files the texts are in and the translation's file, in the background.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.browser.read(cx).files.clone();
        let codepage = self.codepage;
        let file = self.file.clone();
        let task = cx.background_spawn(async move {
            let sources = Sources::load(&files).map_err(|e| e.report())?;
            let texts = sources.texts(codepage);
            let translations = read_po(&file)?;
            Ok::<_, String>((sources, texts, translations))
        });
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((sources, texts, translations)) => {
                        this.sources = Some(Arc::new(sources));
                        this.texts = Arc::new(texts);
                        this.translations = Arc::new(translations);
                        this.state = State::Ready;
                        this.recount();
                        this.refilter(cx);
                    }
                    Err(error) => this.state = State::Failed(error.into()),
                }
                cx.notify();
            });
        }));
    }

    /// Counts the texts each filter shows, and lowers them for searching.
    fn recount(&mut self) {
        self.counts = [0; 5];
        self.lowered = Vec::with_capacity(self.texts.len());
        for text in self.texts.iter() {
            let translation = self.translations.entry(text);
            for (i, (filter, _)) in FILTERS.iter().enumerate() {
                self.counts[i] += usize::from(shows(*filter, text, &self.translations));
            }
            let translated = translation.map_or("", |t| t.text.as_str());
            self.lowered
                .push(format!("{}\n{}\n{translated}", text.original, text.context).to_lowercase());
        }
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let rows = (0..self.texts.len()).filter(|&i| {
            shows(self.filter, &self.texts[i], &self.translations)
                && (query.is_empty() || self.lowered[i].contains(&query))
        });
        self.rows = Rc::new(rows.collect());
        cx.notify();
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(index);
        let value = (self.translations.entry(&self.texts[index]))
            .map(|t| t.text.clone())
            .unwrap_or_default();
        self.editor.update(cx, |editor, cx| {
            editor.set_value(value, window, cx);
            editor.focus(window, cx);
        });
        if let Some(row) = self.rows.iter().position(|&i| i == index) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        cx.notify();
    }

    /// Goes to the text `by` rows on, or to the next one not done if `untranslated`. The list
    /// stays as it was filtered, so the text just translated does not jump away.
    fn step(&mut self, by: isize, untranslated: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.selected.and_then(|s| self.rows.iter().position(|&i| i == s));
        let next = match (current, untranslated) {
            (Some(at), false) => at.checked_add_signed(by).filter(|&r| r < self.rows.len()),
            (None, false) => (!self.rows.is_empty()).then_some(0),
            (at, true) => {
                let start = at.map_or(0, |at| at + 1);
                (start..self.rows.len())
                    .find(|&r| self.translations.get(&self.texts[self.rows[r]]).is_none())
            }
        };
        if let Some(row) = next {
            self.select(self.rows[row], window, cx);
        }
    }

    fn edit(&mut self, value: &str, cx: &mut Context<Self>) {
        let Some(index) = self.selected else { return };
        let texts = self.texts.clone();
        let before = self.translations.entry(&texts[index]).map(|t| t.text.as_str());
        if before.unwrap_or_default() == value {
            return;
        }
        let shown = self.shown_by(index);
        Arc::make_mut(&mut self.translations).set(&texts[index], value);
        self.changed(index, shown, cx);
    }

    fn set_fuzzy(&mut self, fuzzy: bool, cx: &mut Context<Self>) {
        let Some(index) = self.selected else { return };
        let shown = self.shown_by(index);
        let texts = self.texts.clone();
        Arc::make_mut(&mut self.translations).set_fuzzy(&texts[index], fuzzy);
        self.changed(index, shown, cx);
    }

    /// Which filters show a text.
    fn shown_by(&self, index: usize) -> [bool; 5] {
        FILTERS.map(|(filter, _)| shows(filter, &self.texts[index], &self.translations))
    }

    /// Notes a change to one text's translation, given which filters showed it before, and
    /// saves the file a moment later.
    fn changed(&mut self, index: usize, before: [bool; 5], cx: &mut Context<Self>) {
        let after = self.shown_by(index);
        for (count, (was, is)) in self.counts.iter_mut().zip(before.into_iter().zip(after)) {
            *count = *count + usize::from(is) - usize::from(was);
        }
        let text = &self.texts[index];
        let translated = self.translations.entry(text).map_or("", |t| t.text.as_str());
        self.lowered[index] =
            format!("{}\n{}\n{translated}", text.original, text.context).to_lowercase();
        self.saving = Saving::Pending;
        self._save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let Ok(save) = this.update(cx, |this, cx| this.save_task(cx)) else { return };
            save.await;
        }));
        cx.notify();
    }

    /// Writes the file in the background, as it stands now.
    fn save_task(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let (texts, translations, file) =
            (self.texts.clone(), self.translations.clone(), self.file.clone());
        let (game, codepage) = (self.game.clone(), self.codepage);
        let writing = cx.background_spawn(async move {
            write_po(&file, &to_po(&texts, &translations, &game, codepage))
        });
        cx.spawn(async move |this, cx| {
            let result = writing.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = if result.is_ok() { Saving::Saved } else { Saving::Failed };
                cx.notify();
            });
        })
    }

    /// Keeps the translation in another file from now on: one opened, read in place of the
    /// translation there was, or one saved, written with it.
    fn switch(&mut self, opening: bool, window: &mut Window, cx: &mut Context<Self>) {
        let texts = self.texts.clone();
        let task = if opening {
            let prompt = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Open".into()),
            });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(mut paths))) = prompt.await else { return };
                let Some(path) = paths.pop() else { return };
                let reading = path.clone();
                let task = cx.background_spawn(async move {
                    let translations = read_po(&reading)?;
                    let unmatched = translations.unmatched(&texts);
                    Ok::<_, String>((translations, unmatched))
                });
                let result = task.await;
                let _ = this.update_in(cx, |this, window, cx| match result {
                    Ok((translations, unmatched)) => {
                        this.translations = Arc::new(translations);
                        this.use_file(path, window, cx);
                        this.recount();
                        this.refilter(cx);
                        if let Some(index) = this.selected {
                            this.select(index, window, cx);
                        }
                        if unmatched > 0 {
                            let note = format!(
                                "{} of its translations are of texts the game does not have, as \
                                 when a line changed since. They are kept in the file.",
                                grouped(unmatched as i64)
                            );
                            window.push_notification(Notification::info(note), cx);
                        }
                    }
                    Err(error) => window.push_notification(Notification::error(error), cx),
                });
            })
        } else {
            let name = format!("{}.po", self.game);
            let dir = self
                .file
                .parent()
                .map_or_else(|| self.browser.read(cx).game.root.clone(), Path::to_owned);
            let prompt = cx.prompt_for_new_path(&dir, Some(&name));
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(path))) = prompt.await else { return };
                let _ = this.update_in(cx, |this, window, cx| {
                    this.use_file(path, window, cx);
                    this._save = Some(this.save_task(cx));
                });
            })
        };
        self._task = Some(task);
    }

    fn use_file(&mut self, path: PathBuf, _: &mut Window, cx: &mut Context<Self>) {
        let key = {
            let browser = self.browser.read(cx);
            translation_key(&browser.game.root, browser.with_mod.as_deref())
        };
        cx.global_mut::<Prefs>().translations.insert(key, path.clone());
        if let Err(error) = cx.global::<Prefs>().save() {
            eprintln!("adanos: the settings were not saved: {error}");
        }
        self.file = path;
        self.saving = Saving::Saved;
        cx.notify();
    }

    fn open_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stem = (self.file.file_stem())
            .map_or_else(|| "Translation".to_owned(), |s| s.to_string_lossy().into_owned());
        let codepage = self.codepage;
        let browser = self.browser.clone();
        let form = cx.new(|cx| InstallForm::new(browser, stem, codepage, window, cx));
        let this = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (form, this) = (form.clone(), this.clone());
            let ready = form.read(cx).install(cx).is_some();
            dialog
                .bg(appearance::dialog_fill(cx))
                .title("Install the translation")
                .w(px(520.))
                .child(form.clone())
                .footer(
                    DialogFooter::new()
                        .child(Button::new("cancel").label("Cancel").on_click(|_, window, cx| {
                            window.close_dialog(cx);
                        }))
                        .child(
                            Button::new("install")
                                .primary()
                                .label("Install")
                                .disabled(!ready)
                                .on_click(move |_, window, cx| {
                                    let (install, codepage) = {
                                        let form = form.read(cx);
                                        (form.install(cx), form.codepage)
                                    };
                                    let Some(install) = install else { return };
                                    window.close_dialog(cx);
                                    let _ = this.update(cx, |this, cx| {
                                        this.install(install, codepage, window, cx)
                                    });
                                }),
                        ),
                )
        });
    }

    fn install(
        &mut self,
        install: Install,
        codepage: Codepage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sources) = self.sources.clone() else { return };
        let (texts, translations) = (self.texts.clone(), self.translations.clone());
        let game = self.browser.read(cx).game.version();
        self.busy = true;
        cx.notify();
        let task = cx.background_spawn(async move {
            let done =
                translate(&sources, &texts, &translations, codepage).map_err(|e| e.report())?;
            install.write(&done.files, game).map_err(|e| e.report())?;
            Ok::<_, String>((done, install))
        });
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok((done, install)) => {
                        let name =
                            install.archive.file_name().unwrap_or_default().to_string_lossy();
                        let mut note =
                            format!("{} texts translated into {name}.", grouped(done.texts as i64));
                        if let Some(ini) = install.ini.as_ref().and_then(|i| i.file_name()) {
                            note.push_str(&format!(" {} names it now.", ini.to_string_lossy()));
                        }
                        if done.unwritable.is_empty() {
                            window.push_notification(Notification::success(note), cx);
                        } else {
                            note.push_str(&format!(
                                " {} were left as they were: {codepage} has no place for some of \
                                 their letters.",
                                grouped(done.unwritable.len() as i64)
                            ));
                            window.push_notification(Notification::warning(note), cx);
                        }
                    }
                    Err(error) => window.push_notification(Notification::error(error), cx),
                }
                cx.notify();
            });
        }));
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let i = self.rows[ix];
        let text = &self.texts[i];
        let translation = self.translations.entry(text).filter(|t| !t.text.is_empty());
        let selected = self.selected == Some(i);
        let ellipsis = || div().overflow_hidden().text_ellipsis().whitespace_nowrap();
        h_flex()
            .id(ElementId::Name(SharedString::from(format!("text-{i}"))))
            .w_full()
            .h(px(ROW))
            .px_3()
            .gap_3()
            .text_sm()
            .border_b_1()
            .border_color(theme.border)
            .when(selected, |this| this.bg(theme.list_active))
            .when(!selected && ix % 2 == 1, |this| this.bg(theme.list_even))
            .when(!selected, |this| this.hover(|this| this.bg(theme.list_hover)))
            .child(
                v_flex()
                    .w(px(104.))
                    .flex_none()
                    .gap_0p5()
                    .child(Tag::secondary().xsmall().child(text.kind.label()))
                    .when(!text.sure, |this| {
                        this.child(div().text_xs().text_color(theme.warning).child("not sure"))
                    }),
            )
            .child(
                v_flex().flex_1().min_w_0().child(ellipsis().child(text.original.clone())).child(
                    ellipsis()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(text.context.clone()),
                ),
            )
            .child(
                div().flex_1().min_w_0().child(match translation {
                    Some(t) => ellipsis()
                        .when(t.fuzzy, |this| this.text_color(theme.warning))
                        .child(t.text.clone()),
                    None => ellipsis().text_color(theme.muted_foreground).child("—"),
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.select(i, window, cx)))
            .into_any_element()
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let ready = matches!(self.state, State::Ready);
        let saving = match self.saving {
            Saving::Saved => "saved",
            Saving::Pending => "saving…",
            Saving::Failed => "cannot be saved",
        };
        h_flex()
            .h(px(44.))
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .child(Icon::new(IconName::FileText).small().text_color(theme.muted_foreground))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_sm()
                    .child(format!("{} · {saving}", self.file.display()))
                    .when(self.saving == Saving::Failed, |this| this.text_color(theme.danger)),
            )
            .child(
                Button::new("open-po")
                    .ghost()
                    .small()
                    .icon(IconName::FolderOpen)
                    .label("Open…")
                    .tooltip("Work in another .po file, like one translated in another editor")
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.switch(true, window, cx))),
            )
            .child(
                Button::new("save-po")
                    .ghost()
                    .small()
                    .icon(IconName::Save)
                    .label("Save as…")
                    .tooltip("Keep the translation in a .po file of your choice from now on")
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.switch(false, window, cx))),
            )
            .child(
                Button::new("install")
                    .primary()
                    .small()
                    .icon(IconName::HardDrive)
                    .label("Install…")
                    .loading(self.busy)
                    .disabled(!ready || self.translations.is_empty())
                    .tooltip("Write the translated files into an archive the game loads")
                    .on_click(cx.listener(|this, _, window, cx| this.open_install(window, cx))),
            )
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some(index) = self.selected else {
            return div()
                .p_4()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Pick a text to translate it.")
                .into_any_element();
        };
        let text = &self.texts[index];
        let entry = self.translations.entry(text);
        let fuzzy = entry.is_some_and(|t| t.fuzzy);
        let has_translation = entry.is_some_and(|t| !t.text.is_empty());
        let voice = (text.voice.clone()).filter(|v| self.browser.read(cx).files.has_voice(v));
        let playing = voice.as_deref().is_some_and(|v| Voices::playing(cx) == Some(v));
        let mut about = text.kind.label().to_owned();
        if !text.uses.is_empty() {
            about = format!("{about} · {}", text.uses.join(", "));
        }
        v_flex()
            .p_3()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().font_semibold().child(text.context.clone()))
                    .child(about)
                    .when_some(voice, |this, voice| {
                        this.child(
                            Button::new("voice")
                                .ghost()
                                .xsmall()
                                .icon(if playing { IconName::Square } else { IconName::Play })
                                .tooltip(if playing { "Stop" } else { "Play the line" })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let voice = voice.clone();
                                    this.browser.update(cx, |browser, cx| {
                                        browser.toggle_voice(voice, window, cx)
                                    });
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Checkbox::new("fuzzy")
                            .label("To review")
                            .checked(fuzzy)
                            .disabled(!has_translation)
                            .on_click(
                                cx.listener(|this, fuzzy: &bool, _, cx| this.set_fuzzy(*fuzzy, cx)),
                            ),
                    )
                    .child(
                        Button::new("previous")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ArrowLeft)
                            .tooltip("The text before")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.step(-1, false, window, cx)),
                            ),
                    )
                    .child(
                        Button::new("next")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ArrowRight)
                            .tooltip(
                                "The text after (Enter), or the next not translated (Ctrl+Enter)",
                            )
                            .on_click(
                                cx.listener(|this, _, window, cx| this.step(1, false, window, cx)),
                            ),
                    ),
            )
            .when(!text.sure, |this| {
                this.child(div().text_xs().text_color(theme.warning).child(
                    "Adanos is not sure the game shows this; it may be a name the scripts look \
                     up. Leave it empty to keep it.",
                ))
            })
            .child(
                div()
                    .id("original")
                    .max_h(px(120.))
                    .text_sm()
                    .child(text.original.clone())
                    .overflow_y_scrollbar(),
            )
            .child(Textarea::new(&self.editor).small())
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                "Enter goes to the next text, Ctrl+Enter to the next not translated, Shift+Enter \
                 starts a new line. Changes are saved as you type.",
            ))
            .into_any_element()
    }
}

impl Drop for Translator {
    /// Saves a change still waiting for its moment, since the task that would have is dropped
    /// with the view, as when another game is opened.
    fn drop(&mut self) {
        if self.saving == Saving::Pending {
            let po = to_po(&self.texts, &self.translations, &self.game, self.codepage);
            let _ = write_po(&self.file, &po);
        }
    }
}

impl Render for Translator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let body = match &self.state {
            State::Loading => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .child(Spinner::new().large())
                .child(div().text_sm().child("Finding the texts…"))
                .into_any_element(),
            State::Failed(error) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .child(Icon::new(IconName::CircleAlert).size(px(40.)).text_color(theme.danger))
                .child(div().max_w(px(560.)).text_sm().child(error.clone()))
                .into_any_element(),
            State::Ready => {
                let selected = FILTERS.iter().position(|(f, _)| *f == self.filter).unwrap_or(0);
                let labels = (FILTERS.iter().zip(self.counts))
                    .map(|((_, label), count)| format!("{label} {}", grouped(count as i64)));
                let list = uniform_list(
                    "texts",
                    self.rows.len(),
                    cx.processor(|this, range: Range<usize>, _, cx| {
                        range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()
                    }),
                )
                .size_full()
                .track_scroll(&self.scroll);
                v_flex()
                    .size_full()
                    .child(
                        h_flex()
                            .p_2()
                            .gap_3()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                TabBar::new("filters")
                                    .segmented()
                                    .small()
                                    .selected_index(selected)
                                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                        this.filter = FILTERS[*ix].0;
                                        this.refilter(cx);
                                    }))
                                    .children(labels.map(|l| Tab::new().label(l))),
                            )
                            .child(
                                div().flex_1().child(
                                    Input::new(&self.search)
                                        .small()
                                        .prefix(
                                            Icon::new(IconName::Search)
                                                .small()
                                                .text_color(theme.muted_foreground),
                                        )
                                        .cleanable(true),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id("texts-body")
                            .flex_1()
                            .min_h_0()
                            .child(list)
                            .vertical_scrollbar(&self.scroll),
                    )
                    .child(self.render_editor(cx))
                    .into_any_element()
            }
        };
        v_flex()
            .id("translator")
            .track_focus(&self.focus)
            .size_full()
            .bg(theme.background)
            .child(self.render_toolbar(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}

fn shows(filter: Filter, text: &Text, translations: &Translations) -> bool {
    let entry = translations.entry(text).filter(|t| !t.text.is_empty());
    match filter {
        Filter::All => true,
        Filter::Untranslated => entry.is_none(),
        Filter::Translated => entry.is_some_and(|t| !t.fuzzy),
        Filter::Review => entry.is_some_and(|t| t.fuzzy),
        Filter::Unsure => !text.sure,
    }
}

/// The file the game's translation is kept in: the one last used for it, or one in Adanos's
/// data folder named for the game or mod.
fn translation_file(browser: &Entity<Browser>, cx: &App) -> PathBuf {
    let browser = browser.read(cx);
    let key = translation_key(&browser.game.root, browser.with_mod.as_deref());
    if let Some(file) = cx.global::<Prefs>().translations.get(&key) {
        return file.clone();
    }
    let name = browser.with_mod.clone().unwrap_or_else(|| browser.game.name());
    let dir = dirs::data_dir().unwrap_or_else(std::env::temp_dir);
    dir.join("adanos").join("translations").join(format!("{name}.po"))
}

/// The translations in a file, none if there is no file yet.
fn read_po(path: &Path) -> Result<Translations, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match std::fs::read_to_string(path) {
        Ok(text) => Translations::from_po(&text).map_err(|e| format!("Cannot read {name}: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Translations::default()),
        Err(e) => Err(format!("Cannot read {name}: {e}")),
    }
}

/// Writes a file whole beside the old one first, so a failure leaves the old one as it was.
fn write_po(path: &Path, po: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let staging = path.with_extension("po.new");
    std::fs::write(&staging, po)?;
    std::fs::rename(&staging, path)
}

/// Where the translation goes, and in which code page.
pub struct InstallForm {
    browser: Entity<Browser>,
    name: Entity<InputState>,
    codepage: Codepage,
    _subscription: Subscription,
}

impl InstallForm {
    fn new(
        browser: Entity<Browser>,
        name: String,
        codepage: Codepage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let subscription = cx.subscribe_in(&name, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self { browser, name, codepage, _subscription: subscription }
    }

    /// Where the archive goes, if the name is one a file can have.
    fn install(&self, cx: &App) -> Option<Install> {
        let name = self.name.read(cx).value();
        let name = name.trim();
        let fine = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | ' ' | '.');
        if name.is_empty() || !name.chars().all(fine) {
            return None;
        }
        let browser = self.browser.read(cx);
        let chosen = browser.with_mod.as_deref().and_then(|id| browser.game.find_mod(id));
        Some(Install::new(&browser.game, chosen, name))
    }
}

impl Render for InstallForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let install = self.install(cx);
        let root = self.browser.read(cx).game.root.clone();
        let relative = |path: &Path| path.strip_prefix(&root).unwrap_or(path).display().to_string();
        let place = match &install {
            None => "Letters, digits, spaces, dashes and underscores only.".to_owned(),
            Some(Install { archive, ini: None }) => format!(
                "Writes {}. The game loads it, and so does every mod it runs; delete it to go back.",
                relative(archive)
            ),
            Some(Install { archive, ini: Some(ini) }) => format!(
                "Writes {} and names it in {}, kept as it was beside it as .ini.bak. Only this mod \
                 loads it; to go back, take it out of the .ini.",
                relative(archive),
                relative(ini)
            ),
        };
        Form::new()
            .child(
                Field::new().label("Name").description(place).child(Input::new(&self.name).small()),
            )
            .child(
                Field::new()
                    .label("Code page")
                    .description(
                        "The one the translation's fonts are made for. Texts with letters it lacks \
                         stay as they were, and so do those marked for review.",
                    )
                    .child(
                        RadioGroup::vertical("target")
                            .children(Codepage::ALL.iter().map(ToString::to_string))
                            .selected_index(Codepage::ALL.iter().position(|c| *c == self.codepage))
                            .on_change(cx.listener(|this, ix: &usize, _, cx| {
                                this.codepage = Codepage::ALL[*ix];
                                cx.notify();
                            })),
                    ),
            )
            .child(Field::new().label_indent(false).child(div().text_xs().text_color(muted).child(
                "The archive holds the translated scripts and spoken lines. Writing it again \
                 replaces it.",
            )))
    }
}
