//! The game's saves: its save slots beside the one open for changes.

use std::path::Path;
use std::path::PathBuf;

use adanos_content::save::Save;
use adanos_content::save::Slot;
use adanos_content::save::slots;
use gpui_kit::AnyElement;
use gpui_kit::AppContext as _;
use gpui_kit::Context;
use gpui_kit::Entity;
use gpui_kit::EventEmitter;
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
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::h_flex;
use gpui_kit::component::h_resizable;
use gpui_kit::component::resizable_panel;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::v_flex;
use gpui_kit::div;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::px;

use crate::actions::*;
use crate::appearance;
use crate::browser::Browser;
use crate::save_editor::EditorEvent;
use crate::save_editor::SaveEditor;

/// Asks the window to show an instance in the content browser.
pub struct OpenEntry(pub usize);

enum Opened {
    Nothing,
    Loading(PathBuf),
    Failed { path: PathBuf, error: SharedString },
    Editor(Entity<SaveEditor>),
}

pub struct Saves {
    browser: Entity<Browser>,
    folder: Option<PathBuf>,
    slots: Vec<Slot>,
    error: Option<SharedString>,
    opened: Opened,
    pub focus: FocusHandle,
    _loading: Option<Task<()>>,
    _editor: Option<Subscription>,
}

impl EventEmitter<OpenEntry> for Saves {}

impl Saves {
    pub fn new(browser: Entity<Browser>, cx: &mut Context<Self>) -> Self {
        let folder = {
            let b = browser.read(cx);
            b.game.saves_folder(b.with_mod.as_deref())
        };
        let mut saves = Self {
            browser,
            folder,
            slots: Vec::new(),
            error: None,
            opened: Opened::Nothing,
            focus: cx.focus_handle(),
            _loading: None,
            _editor: None,
        };
        saves.refresh(cx);
        saves
    }

    /// The editor of the open save, if one is open.
    fn editor(&self) -> Option<&Entity<SaveEditor>> {
        match &self.opened {
            Opened::Editor(editor) => Some(editor),
            _ => None,
        }
    }

    fn open_path(&self, cx: &gpui_kit::App) -> Option<PathBuf> {
        match &self.opened {
            Opened::Nothing => None,
            Opened::Loading(path) | Opened::Failed { path, .. } => Some(path.clone()),
            Opened::Editor(editor) => Some(editor.read(cx).save().path().to_owned()),
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.slots.clear();
        self.error = None;
        if let Some(folder) = &self.folder {
            match slots(folder) {
                Ok(slots) => self.slots = slots,
                Err(error) => self.error = Some(error.report().into()),
            }
        }
        cx.notify();
    }

    /// Opens a save, first asking whether to drop the open one's changes.
    fn choose(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_path(cx).as_deref() == Some(path.as_path()) {
            return;
        }
        let dirty = self.editor().is_some_and(|e| e.read(cx).is_dirty());
        if !dirty {
            self.open(path, window, cx);
            return;
        }
        let this = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (this, path) = (this.clone(), path.clone());
            dialog
                .bg(appearance::dialog_fill(cx))
                .title("Drop the changes?")
                .w(px(420.))
                .child(div().text_sm().child("The changes to the open save were not written."))
                .footer(
                    DialogFooter::new()
                        .child(Button::new("keep").label("Keep editing").on_click(
                            |_, window, cx| {
                                window.close_dialog(cx);
                            },
                        ))
                        .child(Button::new("drop").danger().label("Drop them").on_click(
                            move |_, window, cx| {
                                window.close_dialog(cx);
                                let _ =
                                    this.update(cx, |this, cx| this.open(path.clone(), window, cx));
                            },
                        )),
                )
        });
    }

    fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.opened = Opened::Loading(path.clone());
        self._editor = None;
        cx.notify();
        let reading = path.clone();
        let task = cx.background_spawn(async move { Save::open(reading).map_err(|e| e.report()) });
        self._loading = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Another save may have been chosen meanwhile.
                if !matches!(&this.opened, Opened::Loading(p) if *p == path) {
                    return;
                }
                match result {
                    Ok(save) => this.show(save, window, cx),
                    Err(error) => this.opened = Opened::Failed { path, error: error.into() },
                }
                cx.notify();
            });
        }));
    }

    fn show(&mut self, save: Save, window: &mut Window, cx: &mut Context<Self>) {
        let browser = self.browser.clone();
        let editor = cx.new(|cx| SaveEditor::new(browser, save, window, cx));
        self._editor = Some(cx.subscribe_in(
            &editor,
            window,
            |this, _, event: &EditorEvent, _, cx| match event {
                EditorEvent::OpenEntry(entry) => cx.emit(OpenEntry(*entry)),
                EditorEvent::Written => this.refresh(cx),
            },
        ));
        self.opened = Opened::Editor(editor);
    }

    fn prompt_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                let _ = this.update_in(cx, |this, window, cx| this.open_folder(path, window, cx));
            }
        })
        .detach();
    }

    /// Shows the saves in a folder; a save's own folder opens that save.
    fn open_folder(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let is_save = slots(path.parent().unwrap_or(&path))
            .is_ok_and(|slots| slots.iter().any(|slot| slot.path == path));
        if is_save {
            self.folder = path.parent().map(Path::to_owned);
            self.refresh(cx);
            self.choose(path, window, cx);
        } else {
            self.folder = Some(path);
            self.refresh(cx);
        }
    }

    fn write(&mut self, _: &WriteSave, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor() {
            editor.update(cx, |editor, cx| editor.write(window, cx));
        }
    }

    fn render_slots(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let open = self.open_path(cx);
        let content = self.browser.read(cx).content();
        let folder = self.folder.as_ref().map_or_else(
            || "No saves folder yet".to_owned(),
            |f| f.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        );

        let rows: Vec<AnyElement> =
            (self.slots.iter().enumerate())
                .map(|(ix, slot)| {
                    let info = &slot.info;
                    let title = content.text(&info.title);
                    let title = if title.trim().is_empty() { "Untitled".to_owned() } else { title };
                    let detail = format!(
                        "{} · {} · day {}, {:02}:{:02}",
                        slot.folder(),
                        info.world,
                        info.day,
                        info.hour,
                        info.minute
                    );
                    let active = open.as_deref() == Some(slot.path.as_path());
                    let path = slot.path.clone();
                    v_flex()
                        .id(("slot", ix))
                        .mx_1()
                        .px_2()
                        .py_1p5()
                        .rounded(theme.radius)
                        .when(active, |this| this.bg(theme.sidebar_accent))
                        .when(!active, |this| this.hover(|this| this.bg(theme.list_hover)))
                        .child(
                            div()
                                .text_sm()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(title),
                        )
                        .child(div().text_xs().text_color(theme.muted_foreground).child(detail))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose(path.clone(), window, cx)
                        }))
                        .into_any_element()
                })
                .collect();

        let empty = match (&self.folder, &self.error) {
            (_, Some(error)) => Some(error.to_string()),
            (None, None) => Some(
                "The game has saved nothing yet. Open a folder of saves to pick one.".to_owned(),
            ),
            (Some(_), None) if self.slots.is_empty() => Some("No saves in this folder.".to_owned()),
            _ => None,
        };

        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                h_flex()
                    .h(px(40.))
                    .px_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme.sidebar_border)
                    .child(
                        Icon::new(IconName::HardDrive).small().text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .child(folder),
                    )
                    .child(
                        Button::new("refresh-saves")
                            .ghost()
                            .small()
                            .icon(IconName::RefreshCw)
                            .tooltip("Look again")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .child(
                        Button::new("open-saves")
                            .ghost()
                            .small()
                            .icon(IconName::FolderOpen)
                            .tooltip("Open another folder of saves…")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.prompt_folder(window, cx)),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .id("slots")
                    .flex_1()
                    .min_h_0()
                    .py_1()
                    .gap_0p5()
                    .children(rows)
                    .when_some(empty, |this, empty| {
                        this.child(
                            div().p_3().text_sm().text_color(theme.muted_foreground).child(empty),
                        )
                    })
                    .overflow_y_scrollbar(),
            )
    }

    fn render_opened(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let centered = || v_flex().size_full().items_center().justify_center().gap_3();
        match &self.opened {
            Opened::Nothing => centered()
                .child(
                    Icon::new(IconName::HardDrive).size(px(40.)).text_color(theme.muted_foreground),
                )
                .child(div().text_sm().text_color(theme.muted_foreground).child(
                    "Pick a save to change what the hero is and has, the quest log and the \
                     scripts' variables.",
                ))
                .into_any_element(),
            Opened::Loading(path) => centered()
                .child(Spinner::new().large())
                .child(div().text_sm().child(format!("Reading {}…", folder_name(path))))
                .into_any_element(),
            Opened::Failed { path, error } => centered()
                .child(Icon::new(IconName::CircleAlert).size(px(40.)).text_color(theme.danger))
                .child(
                    div()
                        .text_lg()
                        .font_semibold()
                        .child(format!("Cannot open {}", folder_name(path))),
                )
                .child(
                    div()
                        .max_w(px(560.))
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(error.clone()),
                )
                .into_any_element(),
            Opened::Editor(editor) => editor.clone().into_any_element(),
        }
    }
}

impl Render for Saves {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("saves")
            .key_context(SAVES)
            .track_focus(&self.focus)
            .size_full()
            .bg(theme.background)
            .on_action(cx.listener(Self::write))
            .child(
                h_resizable("saves-split")
                    .child(
                        resizable_panel()
                            .size(px(280.))
                            .size_range(px(200.)..px(480.))
                            .child(self.render_slots(cx)),
                    )
                    .child(resizable_panel().child(self.render_opened(cx))),
            )
    }
}

fn folder_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}
