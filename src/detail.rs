//! The selected instance in full: what the game shows of it, then every member its code set.
//! Instances it names are links that open them.

use adanos_content::Choice;
use adanos_content::Entry;
use adanos_content::Kind;
use adanos_content::Line;
use adanos_content::Speaker;
use adanos_content::Value;
use gpui_kit::AnyElement;
use gpui_kit::Context;
use gpui_kit::ElementId;
use gpui_kit::InteractiveElement as _;
use gpui_kit::IntoElement;
use gpui_kit::ParentElement as _;
use gpui_kit::SharedString;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::Styled as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::Icon;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::h_flex;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::v_flex;
use gpui_kit::div;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::px;

use crate::browser::Browser;
use crate::browser::grouped;
use crate::voice::Voices;

/// Names for the first six elements of `C_NPC.ATTRIBUTE`, the same in both games.
const ATTRIBUTES: [&str; 6] =
    ["Hit points", "Max hit points", "Mana", "Max mana", "Strength", "Dexterity"];

impl Browser {
    pub(crate) fn render_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(index) = self.selected else {
            let theme = cx.theme();
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Nothing selected")
                .into_any_element();
        };
        let content = self.content();
        let entry = content.entry(index);
        let class = &content.classes[entry.class];

        let mut sections: Vec<AnyElement> = Vec::new();
        match entry.kind {
            Kind::Item => sections.extend(self.item_sections(entry, cx)),
            Kind::Npc => sections.extend(self.npc_sections(entry, cx)),
            Kind::Dialogue => sections.extend(self.dialogue_sections(entry, cx)),
            Kind::Other => {}
        }
        sections.push(self.members_section(entry, cx));

        let theme = cx.theme();
        let header = v_flex()
            .gap_1()
            .child(div().text_xl().font_semibold().child(content.label(index)))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("{} · {}", entry.name, class.name)),
            )
            .when_some(entry.error.clone(), |this, error| {
                this.child(
                    h_flex()
                        .gap_2()
                        .text_xs()
                        .text_color(theme.warning)
                        .child(Icon::new(IconName::CircleAlert).xsmall())
                        .child(format!("Its code stopped early: {error}")),
                )
            });

        v_flex()
            .id(("detail", index))
            .size_full()
            .p_4()
            .gap_5()
            .child(header)
            .children(sections)
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn item_sections(&self, entry: &Entry, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let content = self.content();
        let mut facts = Vec::new();
        if let Some(value) = int(entry, "VALUE", 0) {
            facts.push(fact("Value", format!("{} gold", grouped(value.into())), cx));
        }
        if let Some(visual) = text(entry, "VISUAL", 0).filter(|v| !v.is_empty()) {
            facts.push(fact("Visual", visual, cx));
        }
        if let Some(weight) = int(entry, "WEIGHT", 0).filter(|&w| w != 0) {
            facts.push(fact("Weight", weight.to_string(), cx));
        }

        // The tooltip the inventory shows: a description, then up to six lines with a number.
        let mut tooltip = Vec::new();
        if let Some(description) = text(entry, "DESCRIPTION", 0).filter(|d| !d.trim().is_empty()) {
            tooltip
                .push(div().font_semibold().child(content.text(&description)).into_any_element());
        }
        for i in 0..6 {
            let line = text(entry, "TEXT", i).unwrap_or_default();
            let count = int(entry, "COUNT", i).unwrap_or(0);
            if line.trim().is_empty() && count == 0 {
                continue;
            }
            tooltip.push(
                h_flex()
                    .justify_between()
                    .gap_4()
                    .child(content.text(&line))
                    .when(count != 0, |this| this.child(count.to_string()))
                    .into_any_element(),
            );
        }

        let carried: Vec<AnyElement> = (content.entries.iter().enumerate())
            .filter_map(|(i, e)| {
                let count = e.npc.as_ref()?.inventory.iter().find(|(s, _)| *s == entry.symbol)?.1;
                Some((i, count))
            })
            .map(|(npc, count)| {
                let label = format!("{} ×{count}", content.label(npc));
                self.link(("carrier", npc), label, Some(npc), cx)
            })
            .collect();

        let mut sections = vec![section("Item", facts, cx)];
        if !tooltip.is_empty() {
            sections.push(section("In the inventory", vec![card(tooltip, cx)], cx));
        }
        if !carried.is_empty() {
            let title = format!("Carried by {} NPCs", carried.len());
            sections.push(section(title, vec![wrap(carried)], cx));
        }
        sections
    }

    fn npc_sections(&self, entry: &Entry, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let content = self.content();
        let mut facts = Vec::new();
        if let Some(level) = int(entry, "LEVEL", 0) {
            facts.push(fact("Level", level.to_string(), cx));
        }
        if let Some(guild) = int(entry, "GUILD", 0) {
            facts.push(fact("Guild", guild.to_string(), cx));
        }
        for (i, name) in ATTRIBUTES.iter().enumerate() {
            if let Some(value) = int(entry, "ATTRIBUTE", i as u32) {
                facts.push(fact(name, value.to_string(), cx));
            }
        }
        if let Some(Value::Function(Some(routine))) = value(entry, "DAILY_ROUTINE", 0) {
            facts.push(fact("Daily routine", routine.clone(), cx));
        }

        let mut sections = vec![section("NPC", facts, cx)];
        let Some(npc) = &entry.npc else { return sections };

        let mut looks = Vec::new();
        if let Some(visual) = &npc.visual {
            looks.push(fact("Model", visual.clone(), cx));
        }
        if let Some(body) = &npc.body {
            looks.push(fact(
                "Body",
                format!("{}, texture {}, skin {}", body.mesh, body.texture, body.skin),
                cx,
            ));
            looks.push(fact(
                "Head",
                format!("{}, face {}, teeth {}", body.head, body.face, body.teeth),
                cx,
            ));
            if let Some(armor) = body.armor {
                let target = content.by_symbol(armor);
                let label = target.map_or_else(|| format!("symbol {armor}"), |t| content.label(t));
                looks.push(fact_element("Armour", self.link("armor", label, target, cx), cx));
            }
        }
        if !looks.is_empty() {
            sections.push(section("Looks", looks, cx));
        }

        if !npc.inventory.is_empty() {
            let items = (npc.inventory.iter())
                .map(|&(symbol, count)| {
                    let target = content.by_symbol(symbol);
                    let mut label =
                        target.map_or_else(|| format!("symbol {symbol}"), |t| content.label(t));
                    if count != 1 {
                        label += &format!(" ×{}", grouped(count.into()));
                    }
                    if npc.equipped.contains(&symbol) {
                        label += " (equipped)";
                    }
                    self.link(("item", symbol), label, target, cx)
                })
                .collect();
            sections.push(section("Inventory", vec![wrap(items)], cx));
        }

        if !npc.dialogues.is_empty() {
            let dialogues = (npc.dialogues.iter())
                .map(|&d| self.link(("dialogue", d), content.label(d), Some(d), cx))
                .collect();
            sections.push(section(format!("Dialogues ({})", npc.dialogues.len()), dialogues, cx));
        }
        sections
    }

    fn dialogue_sections(&self, entry: &Entry, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let content = self.content();
        let Some(dialogue) = &entry.dialogue else { return Vec::new() };
        let npc = dialogue.npc.and_then(|s| content.by_symbol(s));

        let mut facts = Vec::new();
        if let Some(symbol) = dialogue.npc {
            let label = npc.map_or_else(|| format!("symbol {symbol}"), |n| content.label(n));
            facts.push(fact_element("NPC", self.link("npc", label, npc, cx), cx));
        }
        let flags: Vec<&str> = [
            ("IMPORTANT", "starts by itself"),
            ("PERMANENT", "permanent"),
            ("TRADE", "opens trade"),
        ]
        .into_iter()
        .filter(|(member, _)| int(entry, member, 0).is_some_and(|v| v != 0))
        .map(|(_, label)| label)
        .collect();
        if !flags.is_empty() {
            facts.push(fact("Kind", flags.join(", "), cx));
        }
        if let Some(order) = int(entry, "NR", 0) {
            facts.push(fact("Order", order.to_string(), cx));
        }
        for (member, label) in [("CONDITION", "Condition"), ("INFORMATION", "Information")] {
            if let Some(Value::Function(Some(function))) = value(entry, member, 0) {
                facts.push(fact(label, function.clone(), cx));
            }
        }

        let speaker = |speaker: &Speaker| match speaker {
            Speaker::Npc => npc.map_or_else(|| "NPC".to_owned(), |n| content.label(n)),
            Speaker::Hero => {
                content.by_name("PC_HERO").map_or_else(|| "Hero".to_owned(), |h| content.label(h))
            }
            Speaker::Other(name) => {
                content.by_name(name).map_or_else(|| name.clone(), |o| content.label(o))
            }
        };

        let mut sections = vec![section("Dialogue", facts, cx)];
        if !dialogue.lines.is_empty() {
            let lines = self.lines(&dialogue.lines, &speaker, cx);
            sections.push(section("Conversation", lines, cx));
        }
        if !dialogue.choices.is_empty() {
            let mut choices = Vec::new();
            self.choices(&dialogue.choices, 0, &speaker, &mut choices, cx);
            sections.push(section("Choices", choices, cx));
        }
        sections
    }

    fn lines(
        &self,
        lines: &[Line],
        speaker: &dyn Fn(&Speaker) -> String,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        let content = self.content();
        let playing = Voices::playing(cx).map(str::to_owned);
        lines
            .iter()
            .map(|line| {
                let said = content.said(line);
                let text =
                    said.map_or_else(|| format!("({})", line.block), |s| content.text(&s.text));
                let voice = said.map(|s| s.voice.clone()).filter(|v| !v.is_empty());
                let hero = line.speaker == Speaker::Hero;
                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .font_semibold()
                            .text_color(if hero { theme.primary } else { theme.foreground })
                            .child(speaker(&line.speaker))
                            .when_some(voice, |this, voice| {
                                let found = self.files.has_voice(&voice);
                                let playing = playing.as_deref() == Some(voice.as_str());
                                let id =
                                    ElementId::Name(SharedString::from(format!("voice-{voice}")));
                                let name = voice.clone();
                                this.child(
                                    h_flex()
                                        .gap_1()
                                        .font_normal()
                                        .text_color(theme.muted_foreground)
                                        .when(found, |this| {
                                            this.child(
                                                Button::new(id)
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(if playing {
                                                        IconName::Square
                                                    } else {
                                                        IconName::Play
                                                    })
                                                    .tooltip(if playing { "Stop" } else { "Play" })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.toggle_voice(
                                                                name.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        },
                                                    )),
                                            )
                                        })
                                        .when(!found, |this| {
                                            this.child(Icon::new(IconName::Mic).xsmall())
                                        })
                                        .child(voice),
                                )
                            }),
                    )
                    .child(div().text_sm().child(text))
                    .into_any_element()
            })
            .collect()
    }

    fn choices(
        &self,
        choices: &[Choice],
        depth: usize,
        speaker: &dyn Fn(&Speaker) -> String,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let content = self.content();
        for choice in choices {
            let indent = px(depth as f32 * 18.);
            let lines = self.lines(&choice.lines, speaker, cx);
            let theme = cx.theme();
            out.push(
                v_flex()
                    .pl(indent)
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_sm()
                            .font_semibold()
                            .child(
                                Icon::new(IconName::ChevronRight).small().text_color(theme.primary),
                            )
                            .child(content.text(&choice.text))
                            .child(
                                div()
                                    .text_xs()
                                    .font_normal()
                                    .text_color(theme.muted_foreground)
                                    .child(choice.function.clone()),
                            ),
                    )
                    .child(v_flex().pl(px(22.)).gap_2().children(lines))
                    .into_any_element(),
            );
            self.choices(&choice.choices, depth + 1, speaker, out, cx);
        }
    }

    fn members_section(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let (foreground, muted, mono) = {
            let theme = cx.theme();
            (theme.foreground, theme.muted_foreground, theme.mono_font_family.clone())
        };
        let content = self.content();
        let rows: Vec<AnyElement> = (entry.members.iter().enumerate())
            .map(|(m, member)| {
                let values: Vec<AnyElement> = (member.values.iter().enumerate())
                    .map(|(i, value)| match value {
                        Value::Int(v) => div().child(v.to_string()).into_any_element(),
                        Value::Float(v) => div().child(v.to_string()).into_any_element(),
                        Value::Text(v) => {
                            div().child(format!("“{}”", content.text(v))).into_any_element()
                        }
                        Value::Function(f) => div()
                            .text_color(if f.is_some() { foreground } else { muted })
                            .child(f.clone().unwrap_or_else(|| "none".into()))
                            .into_any_element(),
                        Value::Instance(symbol) => {
                            let target = symbol.and_then(|s| content.by_symbol(s));
                            let label = match (symbol, target) {
                                (_, Some(t)) => content.entry(t).name.clone(),
                                (Some(s), None) => format!("symbol {s}"),
                                (None, None) => "none".into(),
                            };
                            self.link(("member", m * 1000 + i), label, target, cx)
                        }
                    })
                    .collect();
                h_flex()
                    .items_start()
                    .gap_3()
                    .py_0p5()
                    .text_sm()
                    .child(
                        div()
                            .w(px(170.))
                            .flex_none()
                            .text_color(muted)
                            .font_family(mono.clone())
                            .text_xs()
                            .pt_0p5()
                            .child(member.name.clone()),
                    )
                    .child(h_flex().flex_1().min_w_0().flex_wrap().gap_x_3().children(values))
                    .into_any_element()
            })
            .collect();
        section("Members", rows, cx)
    }

    /// Text that opens an entry when clicked, or plain text when there is none to open.
    fn link(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        target: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (link, hover) = (cx.theme().link, cx.theme().link_hover);
        let label = label.into();
        match target {
            Some(target) => div()
                .id(id)
                .text_color(link)
                .cursor_pointer()
                .hover(move |this| this.text_color(hover).underline())
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| this.navigate(target, window, cx)))
                .into_any_element(),
            None => div().child(label).into_any_element(),
        }
    }
}

fn value<'a>(entry: &'a Entry, member: &str, index: u32) -> Option<&'a Value> {
    entry.members.iter().find(|m| m.name == member)?.values.get(index as usize)
}

fn int(entry: &Entry, member: &str, index: u32) -> Option<i32> {
    match value(entry, member, index)? {
        Value::Int(v) => Some(*v),
        _ => None,
    }
}

fn text(entry: &Entry, member: &str, index: u32) -> Option<String> {
    match value(entry, member, index)? {
        Value::Text(v) => Some(v.clone()),
        _ => None,
    }
}

fn section(
    title: impl Into<SharedString>,
    children: Vec<AnyElement>,
    cx: &Context<Browser>,
) -> AnyElement {
    let theme = cx.theme();
    if children.is_empty() {
        return div().into_any_element();
    }
    v_flex()
        .gap_2()
        .child(
            div().text_xs().font_semibold().text_color(theme.muted_foreground).child(title.into()),
        )
        .child(v_flex().gap_1p5().children(children))
        .into_any_element()
}

fn fact(label: &str, value: impl Into<SharedString>, cx: &Context<Browser>) -> AnyElement {
    fact_element(label, div().child(value.into()).into_any_element(), cx)
}

fn fact_element(label: &str, value: AnyElement, cx: &Context<Browser>) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .items_start()
        .gap_3()
        .text_sm()
        .child(
            div()
                .w(px(130.))
                .flex_none()
                .text_color(theme.muted_foreground)
                .child(label.to_owned()),
        )
        .child(div().flex_1().min_w_0().child(value))
        .into_any_element()
}

fn wrap(children: Vec<AnyElement>) -> AnyElement {
    h_flex().flex_wrap().gap_x_4().gap_y_1().text_sm().children(children).into_any_element()
}

fn card(children: Vec<AnyElement>, cx: &Context<Browser>) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .max_w(px(420.))
        .p_3()
        .gap_1()
        .text_sm()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .children(children)
        .into_any_element()
}
