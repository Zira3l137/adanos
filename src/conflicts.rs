//! The conflict checker: the archives the game loads, newest first, where they overlap and which
//! copy the engine takes, and what one archive's scripts change in another's they replace.

use std::ops::Range;
use std::rc::Rc;

use adanos_content::conflicts::Change;
use adanos_content::conflicts::Report;
use adanos_content::conflicts::Risk;
use adanos_content::conflicts::check;
use gpui_kit::AnyElement;
use gpui_kit::AppContext as _;
use gpui_kit::Context;
use gpui_kit::ElementId;
use gpui_kit::Entity;
use gpui_kit::EventEmitter;
use gpui_kit::FocusHandle;
use gpui_kit::InteractiveElement as _;
use gpui_kit::IntoElement;
use gpui_kit::ParentElement as _;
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
use gpui_kit::component::Icon;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::h_flex;
use gpui_kit::component::h_resizable;
use gpui_kit::component::input::Input;
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::input::InputState;
use gpui_kit::component::resizable_panel;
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

use crate::browser::Browser;
use crate::browser::ROW_HEIGHT;
use crate::browser::grouped;
use crate::saves::OpenEntry;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Files,
    Scripts,
}

/// Which of a script comparison's lists is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Changes {
    Changed,
    Added,
    Lost,
}

const CHANGES: [(Changes, &str); 3] =
    [(Changes::Changed, "Changed"), (Changes::Added, "Added"), (Changes::Lost, "Lost")];

enum State {
    Loading,
    Failed(SharedString),
    Ready(Rc<Report>),
}

pub struct Conflicts {
    browser: Entity<Browser>,
    state: State,
    page: Page,
    /// The archive whose overlaps are shown, by its rank, or all.
    archive: Option<usize>,
    /// `None` for every kind of file.
    risk: Option<Risk>,
    hide_identical: bool,
    search: Entity<InputState>,
    rows: Rc<Vec<usize>>,
    scroll: UniformListScrollHandle,
    /// The script comparison shown, by its index in the report.
    diff: usize,
    changes: Changes,
    change_rows: Rc<Vec<Change>>,
    change_scroll: UniformListScrollHandle,
    pub focus: FocusHandle,
    _task: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<OpenEntry> for Conflicts {}

impl Conflicts {
    pub fn new(browser: Entity<Browser>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search files and names"));
        let subscription =
            cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refilter(cx);
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    this.change_scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
            });
        let mut conflicts = Self {
            browser,
            state: State::Loading,
            page: Page::Files,
            archive: None,
            risk: None,
            hide_identical: true,
            search,
            rows: Rc::default(),
            scroll: UniformListScrollHandle::new(),
            diff: 0,
            changes: Changes::Changed,
            change_rows: Rc::default(),
            change_scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            _task: None,
            _subscription: subscription,
        };
        conflicts.load(window, cx);
        conflicts
    }

    /// Looks through the archives again, in the background, as after one was added or removed.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (game, with_mod) = {
            let browser = self.browser.read(cx);
            let chosen = browser.with_mod.as_deref().and_then(|id| browser.game.find_mod(id));
            (browser.game.clone(), chosen.cloned())
        };
        self.state = State::Loading;
        cx.notify();
        let task = cx.background_spawn(async move {
            // The archives in Data are read again, since one may have been added since.
            let game = adanos_content::Game::open(&game.root).unwrap_or(game);
            let with_mod = with_mod.and_then(|m| game.find_mod(&m.id).cloned());
            check(&game, with_mod.as_ref()).map_err(|e| e.report())
        });
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(report) => State::Ready(Rc::new(report)),
                    Err(error) => State::Failed(error.into()),
                };
                this.archive = None;
                this.diff = 0;
                this.refilter(cx);
                cx.notify();
            });
        }));
    }

    fn report(&self) -> Option<Rc<Report>> {
        match &self.state {
            State::Ready(report) => Some(report.clone()),
            _ => None,
        }
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self.report() else { return };
        let query = self.search.read(cx).value().trim().to_uppercase();
        let rows = (0..report.overlaps.len()).filter(|&i| {
            let overlap = &report.overlaps[i];
            self.risk.is_none_or(|r| r == overlap.risk)
                && self.archive.is_none_or(|a| overlap.archives.contains(&a))
                && !(self.hide_identical && overlap.identical)
                && (query.is_empty() || overlap.path.contains(&query))
        });
        self.rows = Rc::new(rows.collect());

        let changes = report.scripts.get(self.diff).map_or(&[][..], |diff| match self.changes {
            Changes::Changed => diff.changed.as_slice(),
            Changes::Added => diff.added.as_slice(),
            Changes::Lost => diff.removed.as_slice(),
        });
        let changes = changes.iter().filter(|c| query.is_empty() || c.name.contains(&query));
        self.change_rows = Rc::new(changes.cloned().collect());
        cx.notify();
    }

    fn render_archives(&self, report: &Report, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let rows: Vec<AnyElement> = (report.archives.iter().enumerate())
            .map(|(rank, archive)| {
                let selected = self.archive == Some(rank);
                let date =
                    chrono::DateTime::<chrono::Local>::from(archive.time).format("%Y-%m-%d %H:%M");
                let counts = format!(
                    "{} files · {} only here · {} taken · {} lost",
                    grouped(archive.files as i64),
                    grouped(archive.own as i64),
                    grouped(archive.taken as i64),
                    grouped(archive.lost as i64),
                );
                v_flex()
                    .id(("archive", rank))
                    .mx_1()
                    .px_2()
                    .py_1p5()
                    .gap_0p5()
                    .rounded(theme.radius)
                    .when(selected, |this| this.bg(theme.sidebar_accent))
                    .when(!selected, |this| this.hover(|this| this.bg(theme.list_hover)))
                    .child(
                        h_flex()
                            .gap_2()
                            .text_sm()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(archive.name()),
                            )
                            .when(archive.from_mod, |this| {
                                this.child(Tag::primary().xsmall().child("mod"))
                            }),
                    )
                    .child(
                        div().text_xs().text_color(theme.muted_foreground).child(date.to_string()),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(counts))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.archive = if this.archive == Some(rank) { None } else { Some(rank) };
                        this.refilter(cx);
                    }))
                    .into_any_element()
            })
            .collect();
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                h_flex()
                    .h(px(40.))
                    .px_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.sidebar_border)
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("Archives, newest first"),
                    )
                    .child(
                        Button::new("recheck")
                            .ghost()
                            .small()
                            .icon(IconName::RefreshCw)
                            .tooltip("Look through the archives again")
                            .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
                    ),
            )
            .child(
                v_flex()
                    .id("archives")
                    .flex_1()
                    .min_h_0()
                    .py_1()
                    .gap_0p5()
                    .children(rows)
                    .overflow_y_scrollbar(),
            )
            .child(div().p_3().text_xs().text_color(theme.muted_foreground).child(
                "Of two archives with a file, the game takes the newer one's copy. Pick an \
                 archive to see only its files.",
            ))
    }

    fn render_overlap(&self, report: &Report, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let i = self.rows[ix];
        let overlap = &report.overlaps[i];
        let mut archives = overlap.archives.iter().map(|&a| report.archives[a].name());
        let taken = archives.next().unwrap_or_default();
        let others: Vec<String> = archives.collect();
        h_flex()
            .id(ElementId::Name(SharedString::from(format!("overlap-{i}"))))
            .w_full()
            .h(px(ROW_HEIGHT * 2.))
            .px_3()
            .gap_3()
            .text_sm()
            .when(ix % 2 == 1, |this| this.bg(theme.list_even))
            .child(
                div()
                    .w(px(84.))
                    .flex_none()
                    .child(Tag::secondary().xsmall().child(overlap.risk.label())),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(overlap.path.clone()),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(div().font_semibold().text_color(theme.foreground).child(taken))
                            .child(format!("over {}", others.join(", "))),
                    ),
            )
            .when(overlap.identical, |this| {
                this.child(Tag::secondary().xsmall().child("same file"))
            })
            .when(overlap.tie && !overlap.identical, |this| {
                this.child(
                    h_flex()
                        .gap_1()
                        .text_xs()
                        .text_color(theme.warning)
                        .child(Icon::new(IconName::CircleAlert).xsmall())
                        .child("as old: the order decides"),
                )
            })
            .into_any_element()
    }

    fn render_files(&self, report: &Report, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let count = |risk: Risk| {
            (report.overlaps.iter())
                .filter(|o| o.risk == risk && !(self.hide_identical && o.identical))
                .filter(|o| self.archive.is_none_or(|a| o.archives.contains(&a)))
                .count()
        };
        let kinds: Vec<Option<Risk>> =
            std::iter::once(None).chain(Risk::ALL.into_iter().map(Some)).collect();
        let selected = kinds.iter().position(|k| *k == self.risk).unwrap_or(0);
        let labels: Vec<String> = (kinds.iter())
            .map(|kind| match kind {
                None => "All".to_owned(),
                Some(risk) => format!("{} {}", risk.label(), grouped(count(*risk) as i64)),
            })
            .collect();
        let report_rc = self.report();
        let list = uniform_list(
            "overlaps",
            self.rows.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let Some(report) = report_rc.clone() else { return Vec::new() };
                range.map(|ix| this.render_overlap(&report, ix, cx)).collect::<Vec<_>>()
            }),
        )
        .size_full()
        .track_scroll(&self.scroll);
        let shadowed = report.shadowed.len();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .p_2()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        TabBar::new("risks")
                            .segmented()
                            .small()
                            .selected_index(selected)
                            .on_click(cx.listener(move |this, ix: &usize, _, cx| {
                                this.risk = ix.checked_sub(1).map(|i| Risk::ALL[i]);
                                this.refilter(cx);
                            }))
                            .children(labels.into_iter().map(|l| Tab::new().label(l))),
                    )
                    .child(
                        Checkbox::new("hide-identical")
                            .label("Hide the same file")
                            .checked(self.hide_identical)
                            .on_click(cx.listener(|this, hide: &bool, _, cx| {
                                this.hide_identical = *hide;
                                this.refilter(cx);
                            })),
                    ),
            )
            .child(if self.rows.is_empty() {
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No two archives bring different copies of these files.")
                    .into_any_element()
            } else {
                div()
                    .id("overlaps-body")
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&self.scroll)
                    .into_any_element()
            })
            .when(shadowed > 0, |this| {
                this.child(
                    div()
                        .p_2()
                        .border_t_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} loose files under _work do nothing: an archive has them too, and \
                             the game takes the archive's.",
                            grouped(shadowed as i64)
                        )),
                )
            })
            .into_any_element()
    }

    fn render_change(&self, ix: usize, taken: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let change = &self.change_rows[ix];
        // What is lost is not in the scripts the game runs, so the browser does not have it.
        let entry =
            if taken { self.browser.read(cx).content().by_name(&change.name) } else { None };
        h_flex()
            .id(ElementId::Name(SharedString::from(format!("change-{ix}"))))
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_3()
            .gap_3()
            .text_sm()
            .when(ix % 2 == 1, |this| this.bg(theme.list_even))
            .child(
                div()
                    .w(px(84.))
                    .flex_none()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(change.kind),
            )
            .child(match entry {
                Some(entry) => {
                    let (link, hover) = (theme.link, theme.link_hover);
                    div()
                        .id(("change-link", ix))
                        .text_color(link)
                        .cursor_pointer()
                        .hover(move |this| this.text_color(hover).underline())
                        .child(change.name.clone())
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenEntry(entry))))
                        .into_any_element()
                }
                None => div().child(change.name.clone()).into_any_element(),
            })
            .into_any_element()
    }

    fn render_scripts(&self, report: &Report, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        if report.scripts.is_empty() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("No two archives bring compiled scripts.")
                .into_any_element();
        }
        let cards: Vec<AnyElement> = (report.scripts.iter().enumerate())
            .map(|(i, diff)| {
                let selected = i == self.diff;
                let file = diff.path.rsplit('/').next().unwrap_or(&diff.path).to_owned();
                let summary = format!(
                    "{} changed · {} added · {} lost",
                    grouped(diff.changed.len() as i64),
                    grouped(diff.added.len() as i64),
                    grouped(diff.removed.len() as i64)
                );
                v_flex()
                    .id(("diff", i))
                    .p_2()
                    .gap_0p5()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(if selected { theme.primary } else { theme.border })
                    .text_sm()
                    .child(h_flex().gap_1().child(div().font_semibold().child(file)).child(
                        format!(
                            "from {} replaces {}'s",
                            report.archives[diff.taken].name(),
                            report.archives[diff.replaced].name()
                        ),
                    ))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(summary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.diff = i;
                        this.refilter(cx);
                    }))
                    .into_any_element()
            })
            .collect();
        // Names in the scripts the game takes link to the content browser, which shows those.
        let taken = self.changes != Changes::Lost;
        let list = uniform_list(
            "changes",
            self.change_rows.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range.map(|ix| this.render_change(ix, taken, cx)).collect::<Vec<_>>()
            }),
        )
        .size_full()
        .track_scroll(&self.change_scroll);
        let selected = CHANGES.iter().position(|(c, _)| *c == self.changes).unwrap_or(0);
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .id("diffs")
                    .max_h(px(220.))
                    .p_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .children(cards)
                    .overflow_y_scrollbar(),
            )
            .child(
                h_flex().p_2().gap_3().border_b_1().border_color(theme.border).child(
                    TabBar::new("changes")
                        .segmented()
                        .small()
                        .selected_index(selected)
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            this.changes = CHANGES[*ix].0;
                            this.refilter(cx);
                            this.change_scroll.scroll_to_item(0, ScrollStrategy::Top);
                        }))
                        .children(CHANGES.iter().map(|(_, label)| Tab::new().label(*label))),
                ),
            )
            .child(
                div()
                    .id("changes-body")
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&self.change_scroll),
            )
            .into_any_element()
    }
}

impl Render for Conflicts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let report = match &self.state {
            State::Loading => {
                return v_flex()
                    .id("conflicts")
                    .track_focus(&self.focus)
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .bg(theme.background)
                    .child(Spinner::new().large())
                    .child(div().text_sm().child("Looking through the archives…"))
                    .into_any_element();
            }
            State::Failed(error) => {
                return v_flex()
                    .id("conflicts")
                    .track_focus(&self.focus)
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .bg(theme.background)
                    .child(Icon::new(IconName::CircleAlert).size(px(40.)).text_color(theme.danger))
                    .child(div().max_w(px(560.)).text_sm().child(error.clone()))
                    .into_any_element();
            }
            State::Ready(report) => report.clone(),
        };
        let background = theme.background;
        let border = theme.border;
        let pages = [(Page::Files, "Files"), (Page::Scripts, "Scripts")];
        let page = match self.page {
            Page::Files => self.render_files(&report, cx),
            Page::Scripts => self.render_scripts(&report, cx),
        };
        // Made an element at once: the opaque type would keep `cx` borrowed until it is used.
        let archives = self.render_archives(&report, cx).into_any_element();
        div()
            .id("conflicts")
            .track_focus(&self.focus)
            .size_full()
            .bg(background)
            .child(
                h_resizable("conflicts-split")
                    .child(
                        resizable_panel()
                            .size(px(300.))
                            .size_range(px(220.)..px(520.))
                            .child(archives),
                    )
                    .child(
                        resizable_panel().child(
                            v_flex()
                                .size_full()
                                .child(
                                    h_flex()
                                        .h(px(40.))
                                        .px_2()
                                        .gap_3()
                                        .border_b_1()
                                        .border_color(border)
                                        .child(
                                            TabBar::new("conflict-pages")
                                                .underline()
                                                .selected_index(if self.page == Page::Files {
                                                    0
                                                } else {
                                                    1
                                                })
                                                .on_click(cx.listener(
                                                    move |this, ix: &usize, _, cx| {
                                                        this.page = pages[*ix].0;
                                                        cx.notify();
                                                    },
                                                ))
                                                .children(
                                                    pages.iter().map(|(_, l)| Tab::new().label(*l)),
                                                ),
                                        )
                                        .child(div().flex_1().child(
                                            Input::new(&self.search).small().cleanable(true),
                                        )),
                                )
                                .child(div().flex_1().min_h_0().child(page)),
                        ),
                    ),
            )
            .into_any_element()
    }
}
