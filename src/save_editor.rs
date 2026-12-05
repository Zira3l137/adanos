//! One save open for changes: the hero, what they carry, the quest log, which dialogues were told,
//! the scripts' variables, and the save's title and time. Nothing reaches the save's folder until
//! it is written.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use adanos_content::Content;
use adanos_content::Entry;
use adanos_content::Names;
use adanos_content::Value;
use adanos_content::save::GameVersion;
use adanos_content::save::Place;
use adanos_content::save::Save;
use adanos_content::save::Stack;
use adanos_content::save::TopicSection;
use adanos_content::save::TopicStatus;
use adanos_content::save::packed_list;
use gpui_kit::AnyElement;
use gpui_kit::App;
use gpui_kit::AppContext as _;
use gpui_kit::Context;
use gpui_kit::ElementId;
use gpui_kit::Entity;
use gpui_kit::EventEmitter;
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
use gpui_kit::component::Disableable as _;
use gpui_kit::component::Icon;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::Input;
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::input::InputState;
use gpui_kit::component::input::NumberInput;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::Tab;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::v_flex;
use gpui_kit::div;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::px;
use gpui_kit::uniform_list;

use crate::actions::*;
use crate::browser::Browser;
use crate::browser::ROW_HEIGHT;
use crate::browser::grouped;

pub enum EditorEvent {
    /// Show an instance in the content browser.
    OpenEntry(usize),
    /// The save was written, so the list of saves may show it differently.
    Written,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Hero,
    Inventory,
    Quests,
    Dialogues,
    Variables,
    Save,
}

const PAGES: [(Page, &str); 6] = [
    (Page::Hero, "Hero"),
    (Page::Inventory, "Inventory"),
    (Page::Quests, "Quest log"),
    (Page::Dialogues, "Dialogues"),
    (Page::Variables, "Variables"),
    (Page::Save, "Save"),
];

const STATUSES: [&str; 5] = ["Free", "Running", "Success", "Failure", "Obsolete"];

/// A number in the save that a number field edits.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Target {
    Level,
    Experience,
    NextLevel,
    LearningPoints,
    Guild,
    Attribute(usize),
    Protection(usize),
    HitChance(usize),
    TalentValue(usize),
    TalentSkill(usize),
    Amount(Place),
    /// A variable's element, by the variable's index in the save.
    Variable(usize, usize),
    Day,
    Hour,
    Minute,
}

pub struct SaveEditor {
    browser: Entity<Browser>,
    save: Save,
    dirty: bool,
    busy: bool,
    page: Page,
    /// The number fields made so far, kept so that what is typed in them stays.
    fields: HashMap<Target, Entity<InputState>>,
    title: Entity<InputState>,
    title_unwritable: bool,
    item_search: Entity<InputState>,
    item_query: String,
    add_amount: Entity<InputState>,
    variable_search: Entity<InputState>,
    variable_rows: Rc<Vec<usize>>,
    variable_scroll: UniformListScrollHandle,
    variable: Option<usize>,
    dialogue_search: Entity<InputState>,
    dialogue_rows: Rc<Vec<usize>>,
    dialogue_scroll: UniformListScrollHandle,
    /// Each dialogue's description and NPC, in the order of the save's dialogues.
    dialogue_labels: Vec<(String, String)>,
    _task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for SaveEditor {}

impl SaveEditor {
    pub fn new(
        browser: Entity<Browser>,
        save: Save,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title_text = browser.read(cx).content().text(&save.save.info.title);
        let title = cx.new(|cx| InputState::new(window, cx).default_value(title_text));
        let item_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search items"));
        let add_amount = cx.new(|cx| {
            InputState::new(window, cx).step(1.).min(1.).validate(is_number).default_value("1")
        });
        let variable_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search variables"));
        let dialogue_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search dialogues"));

        let subscriptions = vec![
            cx.subscribe_in(&title, window, |this, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = state.read(cx).value();
                    let codepage = this.browser.read(cx).content().codepage;
                    match codepage.encode(&text) {
                        Some(latin1) => {
                            this.title_unwritable = false;
                            if latin1 != this.save.save.info.title {
                                this.save.save.info.title = latin1;
                                this.dirty = true;
                            }
                        }
                        None => this.title_unwritable = true,
                    }
                    cx.notify();
                }
            }),
            cx.subscribe_in(&item_search, window, |this, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.item_query = state.read(cx).value().trim().to_owned();
                    cx.notify();
                }
            }),
            cx.subscribe_in(&variable_search, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter_variables(cx);
                    this.variable_scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
            }),
            cx.subscribe_in(&dialogue_search, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter_dialogues(cx);
                    this.dialogue_scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
            }),
        ];

        let mut editor = Self {
            browser,
            save,
            dirty: false,
            busy: false,
            page: Page::Hero,
            fields: HashMap::new(),
            title,
            title_unwritable: false,
            item_search,
            item_query: String::new(),
            add_amount,
            variable_search,
            variable_rows: Rc::default(),
            variable_scroll: UniformListScrollHandle::new(),
            variable: None,
            dialogue_search,
            dialogue_rows: Rc::default(),
            dialogue_scroll: UniformListScrollHandle::new(),
            dialogue_labels: Vec::new(),
            _task: None,
            _subscriptions: subscriptions,
        };
        editor.label_dialogues(cx);
        editor.filter_variables(cx);
        editor.filter_dialogues(cx);
        editor
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn save(&self) -> &Save {
        &self.save
    }

    fn content<'a>(&self, cx: &'a App) -> &'a Content {
        self.browser.read(cx).content()
    }

    /// Writes the save into its folder in the background, then reads it back from there.
    pub fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty || self.busy {
            return;
        }
        if self.title_unwritable {
            let note = Notification::warning(
                "The title has letters the game's code page has no place for. Change it first.",
            );
            window.push_notification(note, cx);
            return;
        }
        self.busy = true;
        cx.notify();
        let save = self.save.clone();
        let task = cx.background_spawn(async move {
            let backup = save.write().map_err(|e| e.report())?;
            let written = Save::open(save.path()).map_err(|e| e.report())?;
            Ok::<_, String>((backup, written))
        });
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok((backup, written)) => {
                        this.replace(written, window, cx);
                        let name = backup.file_name().unwrap_or_default().to_string_lossy();
                        let note = format!("Written. The save as it was is kept in {name}.");
                        window.push_notification(Notification::success(note), cx);
                        cx.emit(EditorEvent::Written);
                    }
                    Err(error) => window.push_notification(Notification::error(error), cx),
                }
                cx.notify();
            });
        }));
    }

    /// Reads the save again, dropping the changes.
    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        let path = self.save.path().to_owned();
        let task = cx.background_spawn(async move { Save::open(path).map_err(|e| e.report()) });
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(save) => this.replace(save, window, cx),
                    Err(error) => window.push_notification(Notification::error(error), cx),
                }
                cx.notify();
            });
        }));
    }

    fn replace(&mut self, save: Save, window: &mut Window, cx: &mut Context<Self>) {
        self.save = save;
        self.dirty = false;
        self.fields.clear();
        let title = self.content(cx).text(&self.save.save.info.title);
        self.title.update(cx, |state, cx| state.set_value(title, window, cx));
        self.title_unwritable = false;
        self.label_dialogues(cx);
        self.filter_variables(cx);
        self.filter_dialogues(cx);
    }

    fn value(&self, target: Target) -> i32 {
        let save = &self.save;
        let data = &save.save.data;
        let hero = save.hero();
        let talent = |i: usize| hero.and_then(|h| h.talents.get(i).copied().flatten());
        match target {
            Target::Level => hero.map_or(0, |h| h.level),
            Target::Experience => hero.map_or(0, |h| h.xp),
            Target::NextLevel => hero.map_or(0, |h| h.xp_next_level),
            Target::LearningPoints => hero.map_or(0, |h| h.lp),
            Target::Guild => hero.map_or(0, |h| h.guild),
            Target::Attribute(i) => hero.map_or(0, |h| h.attributes[i]),
            Target::Protection(i) => hero.map_or(0, |h| h.protection[i]),
            Target::HitChance(i) => hero.map_or(0, |h| h.hit_chances[i]),
            Target::TalentValue(i) => talent(i).map_or(0, |t| t.value),
            Target::TalentSkill(i) => talent(i).map_or(0, |t| t.skill),
            Target::Amount(place) => {
                save.inventory().into_iter().find(|s| s.place == place).map_or(0, |s| s.amount)
            }
            Target::Variable(v, i) => data.symbols[v].values[i],
            Target::Day => data.day,
            Target::Hour => data.hour,
            Target::Minute => data.minute,
        }
    }

    fn apply(&mut self, target: Target, value: i32) {
        if self.value(target) == value {
            return;
        }
        let data = &self.save.save.data;
        let time = (data.day, data.hour, data.minute);
        match target {
            // A packed line set to none would go, and the lines after it would move under their
            // fields; taking items away is the bin's job.
            Target::Amount(place) => self.save.set_amount(place, value.max(1)),
            Target::Variable(v, i) => self.save.save.data.symbols[v].values[i] = value,
            Target::Day => self.save.set_time(value, time.1, time.2),
            Target::Hour => self.save.set_time(time.0, value, time.2),
            Target::Minute => self.save.set_time(time.0, time.1, value),
            _ => {
                let Some(hero) = self.save.hero_mut() else { return };
                match target {
                    Target::Level => hero.level = value,
                    Target::Experience => hero.xp = value,
                    Target::NextLevel => hero.xp_next_level = value,
                    Target::LearningPoints => hero.lp = value,
                    Target::Guild => hero.guild = value,
                    Target::Attribute(i) => hero.attributes[i] = value,
                    Target::Protection(i) => hero.protection[i] = value,
                    Target::HitChance(i) => hero.hit_chances[i] = value,
                    Target::TalentValue(i) => {
                        if let Some(Some(talent)) = hero.talents.get_mut(i) {
                            talent.value = value;
                        }
                    }
                    Target::TalentSkill(i) => {
                        if let Some(Some(talent)) = hero.talents.get_mut(i) {
                            talent.skill = value;
                        }
                    }
                    _ => {}
                }
            }
        }
        self.dirty = true;
    }

    /// The field of a number, made the first time it is shown.
    fn number(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(state) = self.fields.get(&target) {
            return state.clone();
        }
        let value = self.value(target);
        let range = match target {
            Target::Amount(_) => Some((1., f64::from(i32::MAX))),
            Target::Hour => Some((0., 23.)),
            Target::Minute => Some((0., 59.)),
            Target::Day => Some((0., f64::from(i32::MAX))),
            _ => None,
        };
        let state = cx.new(|cx| {
            let state = InputState::new(window, cx)
                .step(1.)
                .validate(is_number)
                .default_value(value.to_string());
            match range {
                Some((min, max)) => state.min(min).max(max),
                None => state,
            }
        });
        let subscription =
            cx.subscribe_in(&state, window, move |this, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(value) = state.read(cx).value().trim().parse::<i32>()
                {
                    this.apply(target, value);
                    cx.notify();
                }
            });
        self._subscriptions.push(subscription);
        self.fields.insert(target, state.clone());
        state
    }

    /// Forgets the amount fields, whose packed lines may have moved.
    fn inventory_changed(&mut self, cx: &mut Context<Self>) {
        self.fields.retain(|target, _| !matches!(target, Target::Amount(_)));
        self.dirty = true;
        cx.notify();
    }

    fn give(&mut self, entry: usize, cx: &mut Context<Self>) {
        let amount = self.add_amount.read(cx).value().trim().parse::<i32>().unwrap_or(1).max(1);
        let (name, mainflag) = {
            let entry = self.content(cx).entry(entry);
            (entry.name.clone(), int(entry, "MAINFLAG").unwrap_or(0))
        };
        let list = packed_list(self.save.game(), mainflag);
        self.save.add(&name, amount, list);
        self.inventory_changed(cx);
    }

    fn take(&mut self, place: Place, cx: &mut Context<Self>) {
        if self.save.remove(place) {
            self.inventory_changed(cx);
        }
    }

    fn label_dialogues(&mut self, cx: &App) {
        let content = self.browser.read(cx).content();
        self.dialogue_labels = (self.save.save.data.infos.iter())
            .map(|info| {
                let Some(entry) = content.by_name(&info.name) else {
                    return (info.name.clone(), String::new());
                };
                let npc = (content.entry(entry).dialogue.as_ref())
                    .and_then(|d| d.npc)
                    .and_then(|npc| content.by_symbol(npc))
                    .map(|npc| content.label(npc))
                    .unwrap_or_default();
                (content.label(entry), npc)
            })
            .collect();
    }

    fn filter_dialogues(&mut self, cx: &mut Context<Self>) {
        let query = self.dialogue_search.read(cx).value().trim().to_lowercase();
        let infos = &self.save.save.data.infos;
        let rows = (0..infos.len()).filter(|&i| {
            let (label, npc) = &self.dialogue_labels[i];
            query.is_empty()
                || infos[i].name.to_lowercase().contains(&query)
                || label.to_lowercase().contains(&query)
                || npc.to_lowercase().contains(&query)
        });
        self.dialogue_rows = Rc::new(rows.collect());
        cx.notify();
    }

    fn filter_variables(&mut self, cx: &mut Context<Self>) {
        let query = self.variable_search.read(cx).value().trim().to_uppercase();
        let symbols = &self.save.save.data.symbols;
        let rows = (0..symbols.len()).filter(|&i| symbols[i].name.contains(&query));
        self.variable_rows = Rc::new(rows.collect());
        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let info = &self.save.save.info;
        let title = self.content(cx).text(&info.title);
        let folder = self.save.path().file_name().unwrap_or_default().to_string_lossy();
        let detail = format!(
            "{folder} · {} · day {}, {:02}:{:02}",
            info.world, info.day, info.hour, info.minute
        );
        h_flex()
            .h(px(48.))
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_semibold()
                            .child(if title.trim().is_empty() { "Untitled".into() } else { title }),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(detail)),
            )
            .when(self.dirty, |this| this.child(Tag::warning().xsmall().child("Not written")))
            .child(
                Button::new("revert")
                    .ghost()
                    .small()
                    .icon(IconName::RotateCcw)
                    .tooltip("Read the save again, dropping the changes")
                    .disabled(!self.dirty || self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.revert(window, cx))),
            )
            .child(
                Button::new("write")
                    .primary()
                    .small()
                    .icon(IconName::Save)
                    .label("Write")
                    .loading(self.busy)
                    .disabled(!self.dirty)
                    .tooltip_with_action("Write the save", &WriteSave, Some(SAVES))
                    .on_click(cx.listener(|this, _, window, cx| this.write(window, cx))),
            )
    }

    fn render_hero(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(hero) = self.save.hero() else {
            return message("The world the save is in has no hero.", cx);
        };
        let gothic2 = self.save.game() == GameVersion::Gothic2;
        let talents: Vec<usize> =
            (hero.talents.iter().enumerate()).filter_map(|(i, t)| t.map(|_| i)).collect();
        let guild = hero.guild;
        let names = self.content(cx).names.clone();
        let name = |group: &std::collections::BTreeMap<i32, String>, i: usize, fallback: &str| {
            let i = i as i32;
            group.get(&i).map_or_else(|| format!("{fallback} {i}"), |n| Names::pretty(n))
        };

        let mut progress = Vec::new();
        for (label, target) in [
            ("Level", Target::Level),
            ("Experience", Target::Experience),
            ("Next level at", Target::NextLevel),
            ("Learning points", Target::LearningPoints),
        ] {
            let state = self.number(target, window, cx);
            progress.push(number_row(label, &state, None, cx));
        }
        let state = self.number(Target::Guild, window, cx);
        let guild_name = names.guilds.get(&guild).map(|n| Names::pretty(n));
        progress.push(number_row("Guild", &state, guild_name, cx));

        let mut attributes = Vec::new();
        for i in 0..8 {
            let state = self.number(Target::Attribute(i), window, cx);
            attributes.push(number_row(&name(&names.attributes, i, "Attribute"), &state, None, cx));
        }
        let mut protection = Vec::new();
        for i in 0..8 {
            let state = self.number(Target::Protection(i), window, cx);
            let label = name(&names.protections, i, "Protection");
            protection.push(number_row(&label, &state, None, cx));
        }
        let mut skills = Vec::new();
        for i in talents {
            let value = self.number(Target::TalentValue(i), window, cx);
            let skill = self.number(Target::TalentSkill(i), window, cx);
            skills.push(talent_row(&name(&names.talents, i, "Talent"), &value, &skill, cx));
        }
        let mut chances = Vec::new();
        if gothic2 {
            // The engine keeps a chance for each fighting talent, from one-handed (1) on.
            for i in 0..4 {
                let state = self.number(Target::HitChance(i), window, cx);
                let label = name(&names.talents, i + 1, "Talent");
                chances.push(number_row(&label, &state, Some("%".into()), cx));
            }
        }

        let column = |sections: Vec<AnyElement>| v_flex().w(px(400.)).gap_6().children(sections);
        h_flex()
            .id("hero")
            .size_full()
            .p_4()
            .gap_8()
            .items_start()
            .flex_wrap()
            .child(column(vec![
                section("Progress", progress, cx),
                section("Attributes", attributes, cx),
            ]))
            .child(column(vec![
                section("Protection", protection, cx),
                section("Hit chances", chances, cx),
            ]))
            .child(column(vec![section("Talents · value and skill", skills, cx)]))
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn render_inventory(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.save.hero().is_none() {
            return message("The world the save is in has no hero.", cx);
        }
        let stacks: Vec<(Stack, String, Option<usize>)> = {
            let content = self.content(cx);
            (self.save.inventory().into_iter())
                .map(|stack| {
                    let entry = content.by_name(&stack.instance);
                    let label = entry.map_or_else(|| stack.instance.clone(), |e| content.label(e));
                    (stack, label, entry)
                })
                .collect()
        };
        let count = stacks.len();
        let mut rows = Vec::with_capacity(count);
        for (ix, (stack, label, entry)) in stacks.into_iter().enumerate() {
            let amount = self.number(Target::Amount(stack.place), window, cx);
            rows.push(self.stack_row(ix, stack, label, entry, &amount, cx));
        }
        let theme = cx.theme();
        let list = v_flex()
            .id("stacks")
            .flex_1()
            .h_full()
            .p_3()
            .gap_0p5()
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{} kinds of items", grouped(count as i64))),
            )
            .children(rows)
            .overflow_y_scrollbar();
        h_flex()
            .size_full()
            .items_start()
            .child(list)
            .child(self.render_give(cx))
            .into_any_element()
    }

    fn stack_row(
        &self,
        ix: usize,
        stack: Stack,
        label: String,
        entry: Option<usize>,
        amount: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let place = stack.place;
        let label = match entry {
            Some(entry) => link(("stack-link", ix), label, entry, cx),
            None => div().child(label).into_any_element(),
        };
        h_flex()
            .id(("stack", ix))
            .w_full()
            .px_2()
            .py_1()
            .gap_3()
            .rounded(theme.radius)
            .text_sm()
            .hover(|this| this.bg(theme.list_hover))
            .child(
                v_flex().flex_1().min_w_0().child(label).child(
                    div().text_xs().text_color(theme.muted_foreground).child(stack.instance),
                ),
            )
            .when(stack.equipped, |this| this.child(Tag::secondary().xsmall().child("Equipped")))
            .child(NumberInput::new(amount).small().w(px(130.)))
            .child(
                Button::new(("take", ix))
                    .ghost()
                    .small()
                    .icon(IconName::Trash)
                    .disabled(stack.equipped)
                    .tooltip(if stack.equipped { "Equipped items stay" } else { "Take away" })
                    .on_click(cx.listener(move |this, _, _, cx| this.take(place, cx))),
            )
            .into_any_element()
    }

    /// The items the scripts define, to give the hero.
    fn render_give(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let found: Vec<(usize, String, String)> = {
            let content = self.content(cx);
            let items = content.classes.iter().position(|c| c.kind == adanos_content::Kind::Item);
            (items.map(|class| content.search(class, &self.item_query)).unwrap_or_default())
                .into_iter()
                .take(100)
                .map(|e| (e, content.label(e), content.entry(e).name.clone()))
                .collect()
        };
        let theme = cx.theme();
        let rows: Vec<AnyElement> = (found.into_iter())
            .map(|(entry, label, name)| {
                h_flex()
                    .id(("give-row", entry))
                    .px_2()
                    .py_0p5()
                    .gap_2()
                    .rounded(theme.radius)
                    .hover(|this| this.bg(theme.list_hover))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(label),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(name)),
                    )
                    .child(
                        Button::new(("give", entry))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .tooltip("Give")
                            .on_click(cx.listener(move |this, _, _, cx| this.give(entry, cx))),
                    )
                    .into_any_element()
            })
            .collect();
        v_flex()
            .w(px(340.))
            .h_full()
            .flex_none()
            .p_3()
            .gap_2()
            .border_l_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(theme.muted_foreground)
                    .child("Give items"),
            )
            .child(
                Input::new(&self.item_search)
                    .small()
                    .prefix(Icon::new(IconName::Search).small().text_color(theme.muted_foreground))
                    .cleanable(true),
            )
            .child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(div().text_color(theme.muted_foreground).child("How many"))
                    .child(NumberInput::new(&self.add_amount).small().w(px(130.))),
            )
            .child(
                v_flex()
                    .id("give-list")
                    .flex_1()
                    .min_h_0()
                    .gap_0p5()
                    .children(rows)
                    .overflow_y_scrollbar(),
            )
    }

    fn render_quests(&self, cx: &mut Context<Self>) -> AnyElement {
        let topics: Vec<(String, TopicSection, TopicStatus, Vec<String>)> = {
            let content = self.content(cx);
            (self.save.save.data.log.iter())
                .map(|t| {
                    let entries = t.entries.iter().map(|e| content.text(e)).collect();
                    (content.text(&t.description), t.section, t.status, entries)
                })
                .collect()
        };
        if topics.is_empty() {
            return message("The quest log is empty.", cx);
        }
        let theme = cx.theme();
        let cards: Vec<AnyElement> = (topics.into_iter().enumerate())
            .map(|(i, (title, section, status, entries))| {
                let kind = match section {
                    TopicSection::Missions => "Mission",
                    TopicSection::Notes => "Note",
                };
                v_flex()
                    .max_w(px(720.))
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().min_w_0().font_semibold().child(title))
                            .child(Tag::secondary().xsmall().child(kind)),
                    )
                    .child(
                        RadioGroup::horizontal(("status", i))
                            .children(STATUSES)
                            .selected_index(Some(status.raw() as usize))
                            .on_change(cx.listener(move |this, ix: &usize, _, cx| {
                                let status = TopicStatus::from_raw(*ix as u32);
                                if this.save.save.data.log[i].status != status {
                                    this.save.save.data.log[i].status = status;
                                    this.dirty = true;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .children(entries.into_iter().map(|e| div().child(e))),
                    )
                    .into_any_element()
            })
            .collect();
        v_flex()
            .id("quests")
            .size_full()
            .p_4()
            .gap_3()
            .children(cards)
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn render_dialogues(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let infos = &self.save.save.data.infos;
        let told = infos.iter().filter(|i| i.told).count();
        let list = uniform_list(
            "dialogue-rows",
            self.dialogue_rows.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.map(|ix| this.render_dialogue_row(ix, cx)).collect::<Vec<_>>()
            }),
        )
        .size_full()
        .track_scroll(&self.dialogue_scroll);
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .p_2()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div().flex_1().child(
                            Input::new(&self.dialogue_search)
                                .small()
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .small()
                                        .text_color(theme.muted_foreground),
                                )
                                .cleanable(true),
                        ),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(format!(
                        "{} of {} told",
                        grouped(told as i64),
                        grouped(infos.len() as i64)
                    ))),
            )
            .child(
                div()
                    .id("dialogue-body")
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&self.dialogue_scroll),
            )
            .into_any_element()
    }

    fn render_dialogue_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let i = self.dialogue_rows[ix];
        let info = &self.save.save.data.infos[i];
        let (label, npc) = &self.dialogue_labels[i];
        let entry = self.content(cx).by_name(&info.name);
        let note =
            if npc.is_empty() { info.name.clone() } else { format!("{npc} · {}", info.name) };
        h_flex()
            .id(ElementId::Name(SharedString::from(format!("info-{i}"))))
            .w_full()
            .h(px(ROW_HEIGHT + 8.))
            .px_3()
            .gap_3()
            .text_sm()
            .when(ix % 2 == 1, |this| this.bg(theme.list_even))
            .child(Checkbox::new(("told", i)).checked(info.told).on_click(cx.listener(
                move |this, told: &bool, _, cx| {
                    this.save.save.data.infos[i].told = *told;
                    this.dirty = true;
                    cx.notify();
                },
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(match entry {
                        Some(entry) => link(("info-link", i), label.clone(), entry, cx),
                        None => div().child(label.clone()).into_any_element(),
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(320.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(note),
            )
            .into_any_element()
    }

    fn render_variables(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let list = uniform_list(
            "variable-rows",
            self.variable_rows.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.map(|ix| this.render_variable_row(ix, cx)).collect::<Vec<_>>()
            }),
        )
        .size_full()
        .track_scroll(&self.variable_scroll);

        let editor = match self.variable {
            Some(v) => {
                let len = self.save.save.data.symbols[v].values.len();
                let mut rows = Vec::with_capacity(len);
                for i in 0..len {
                    let state = self.number(Target::Variable(v, i), window, cx);
                    let label = if len == 1 { "Value".to_owned() } else { format!("[{i}]") };
                    rows.push(number_row(&label, &state, None, cx));
                }
                let name = self.save.save.data.symbols[v].name.clone();
                v_flex()
                    .id(("variable", v))
                    .size_full()
                    .p_4()
                    .gap_3()
                    .child(div().font_semibold().child(name))
                    .child(v_flex().gap_1p5().children(rows))
                    .overflow_y_scrollbar()
                    .into_any_element()
            }
            None => message("Pick a variable to change it.", cx),
        };

        let theme = cx.theme();
        h_flex()
            .size_full()
            .child(
                v_flex()
                    .w(px(440.))
                    .h_full()
                    .flex_none()
                    .border_r_1()
                    .border_color(theme.border)
                    .child(
                        h_flex().p_2().border_b_1().border_color(theme.border).child(
                            Input::new(&self.variable_search)
                                .small()
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .small()
                                        .text_color(theme.muted_foreground),
                                )
                                .cleanable(true),
                        ),
                    )
                    .child(
                        div()
                            .id("variable-body")
                            .flex_1()
                            .min_h_0()
                            .child(list)
                            .vertical_scrollbar(&self.variable_scroll),
                    ),
            )
            .child(div().flex_1().h_full().child(editor))
            .into_any_element()
    }

    fn render_variable_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let v = self.variable_rows[ix];
        let symbol = &self.save.save.data.symbols[v];
        let mut preview: Vec<String> = symbol.values.iter().take(6).map(i32::to_string).collect();
        if symbol.values.len() > 6 {
            preview.push(format!("… {} in all", symbol.values.len()));
        }
        let selected = self.variable == Some(v);
        h_flex()
            .id(ElementId::Name(SharedString::from(format!("var-{v}"))))
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_3()
            .gap_3()
            .text_sm()
            .when(selected, |this| this.bg(theme.list_active))
            .when(!selected && ix % 2 == 1, |this| this.bg(theme.list_even))
            .when(!selected, |this| this.hover(|this| this.bg(theme.list_hover)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(symbol.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(180.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(preview.join(", ")),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.variable = Some(v);
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let day = self.number(Target::Day, window, cx);
        let hour = self.number(Target::Hour, window, cx);
        let minute = self.number(Target::Minute, window, cx);
        let info = &self.save.save.info;
        let played = info.play_time_seconds.max(0);
        let version = if info.version_app_name.is_empty() {
            format!("Gothic {}.{}", info.version_major, info.version_minor)
        } else {
            info.version_app_name.clone()
        };
        let facts = vec![
            fact("World", info.world.clone(), cx),
            fact("Saved", info.save_date.clone(), cx),
            fact("Played", format!("{}:{:02} hours", played / 3600, played / 60 % 60), cx),
            fact("Game", version, cx),
            fact("Folder", self.save.path().display().to_string(), cx),
        ];

        let theme = cx.theme();
        let mut title = vec![
            h_flex()
                .gap_3()
                .text_sm()
                .child(
                    div().w(px(150.)).flex_none().text_color(theme.muted_foreground).child("Title"),
                )
                .child(div().w(px(360.)).child(Input::new(&self.title).small()))
                .into_any_element(),
        ];
        if self.title_unwritable {
            let codepage = self.content(cx).codepage;
            title.push(
                div()
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child(format!("{codepage} has no place for some of these letters."))
                    .into_any_element(),
            );
        }
        let time = vec![
            number_row("Day", &day, None, cx),
            number_row("Hour", &hour, None, cx),
            number_row("Minute", &minute, None, cx),
        ];
        v_flex()
            .id("save-page")
            .size_full()
            .p_4()
            .gap_6()
            .child(section("In the load menu", title, cx))
            .child(section("Time of day", time, cx))
            .child(section("About", facts, cx))
            .overflow_y_scrollbar()
            .into_any_element()
    }
}

impl Render for SaveEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match self.page {
            Page::Hero => self.render_hero(window, cx),
            Page::Inventory => self.render_inventory(window, cx),
            Page::Quests => self.render_quests(cx),
            Page::Dialogues => self.render_dialogues(cx),
            Page::Variables => self.render_variables(window, cx),
            Page::Save => self.render_save(window, cx),
        };
        let selected = PAGES.iter().position(|(p, _)| *p == self.page).unwrap_or(0);
        v_flex()
            .size_full()
            .child(self.render_header(cx))
            .child(
                TabBar::new("save-pages")
                    .underline()
                    .px_2()
                    .selected_index(selected)
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.page = PAGES[*ix].0;
                        cx.notify();
                    }))
                    .children(PAGES.iter().map(|(_, label)| Tab::new().label(*label))),
            )
            .child(div().flex_1().min_h_0().child(page))
    }
}

/// Whole numbers, and what typing one passes through.
fn is_number(text: &str, _: &mut App) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    digits.len() <= 10 && digits.chars().all(|c| c.is_ascii_digit())
}

fn int(entry: &Entry, member: &str) -> Option<i32> {
    match entry.members.iter().find(|m| m.name == member)?.values.first()? {
        Value::Int(v) => Some(*v),
        _ => None,
    }
}

fn link(
    id: impl Into<ElementId>,
    label: String,
    entry: usize,
    cx: &Context<SaveEditor>,
) -> AnyElement {
    let (link, hover) = (cx.theme().link, cx.theme().link_hover);
    div()
        .id(id)
        .text_color(link)
        .cursor_pointer()
        .hover(move |this| this.text_color(hover).underline())
        .child(label)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::OpenEntry(entry))))
        .into_any_element()
}

fn section(title: &str, children: Vec<AnyElement>, cx: &App) -> AnyElement {
    if children.is_empty() {
        return div().into_any_element();
    }
    v_flex()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().muted_foreground)
                .child(title.to_owned()),
        )
        .child(v_flex().gap_1p5().children(children))
        .into_any_element()
}

fn label_cell(label: &str, cx: &App) -> impl IntoElement {
    div()
        .w(px(150.))
        .flex_none()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_color(cx.theme().muted_foreground)
        .child(label.to_owned())
}

fn number_row(
    label: &str,
    state: &Entity<InputState>,
    note: Option<String>,
    cx: &App,
) -> AnyElement {
    h_flex()
        .gap_3()
        .text_sm()
        .child(label_cell(label, cx))
        .child(NumberInput::new(state).small().w(px(140.)))
        .when_some(note, |this, note| {
            this.child(div().text_xs().text_color(cx.theme().muted_foreground).child(note))
        })
        .into_any_element()
}

fn talent_row(
    label: &str,
    value: &Entity<InputState>,
    skill: &Entity<InputState>,
    cx: &App,
) -> AnyElement {
    h_flex()
        .gap_3()
        .text_sm()
        .child(label_cell(label, cx))
        .child(NumberInput::new(value).small().w(px(110.)))
        .child(NumberInput::new(skill).small().w(px(110.)))
        .into_any_element()
}

fn fact(label: &str, value: String, cx: &App) -> AnyElement {
    h_flex()
        .items_start()
        .gap_3()
        .text_sm()
        .child(label_cell(label, cx))
        .child(div().flex_1().min_w_0().child(value))
        .into_any_element()
}

fn message(text: &str, cx: &App) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.to_owned())
        .into_any_element()
}
