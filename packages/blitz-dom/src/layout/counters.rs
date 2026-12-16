use std::collections::HashMap;
use std::fmt::Write as _;

use blitz_traits::node_id::NodeId;
use style::Atom;
use style::counter_style::{CounterStyle, Symbol, SymbolsType};
use style::data::ElementStyles;
use style::properties::ComputedValues;
use style::properties::style_structs::Counters as CountersStruct;
use style::values::computed::{Contain, Content, ContentItem};

use crate::BaseDocument;
use crate::document::DocumentFlags;
use crate::layout::damage::ALL_DAMAGE;

const AFTER_PSEUDO_IDX: usize = 0;
const BEFORE_PSEUDO_IDX: usize = 1;

const LOWER_GREEK: [char; 24] = [
    'α', 'β', 'γ', 'δ', 'ε', 'ζ', 'η', 'θ', 'ι', 'κ', 'λ', 'μ', 'ν', 'ξ', 'ο', 'π', 'ρ', 'σ', 'τ',
    'υ', 'φ', 'χ', 'ψ', 'ω',
];

const CJK_DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];

const UPPER_ROMAN: [(i32, &str); 13] = [
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const LOWER_ROMAN: [(i32, &str); 13] = [
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];

const MAX_SYMBOLIC_REPEATS: i32 = 1000;

struct CounterEntry {
    value: i32,
    scope_id: usize,
}

#[derive(Default)]
pub(crate) struct CounterState {
    stacks: HashMap<Atom, Vec<CounterEntry>>,
    undo_log: Vec<Atom>,
    next_scope_id: usize,
}

impl CounterState {
    fn alloc_scope(&mut self) -> usize {
        self.next_scope_id += 1;
        self.next_scope_id
    }

    fn undo_mark(&self) -> usize {
        self.undo_log.len()
    }

    fn unwind(&mut self, mark: usize) {
        while self.undo_log.len() > mark {
            if let Some(name) = self.undo_log.pop() {
                if let Some(stack) = self.stacks.get_mut(&name) {
                    stack.pop();
                }
            }
        }
    }

    fn reset(&mut self, name: &Atom, value: i32, scope_id: usize) {
        let stack = self.stacks.entry(name.clone()).or_default();
        if let Some(top) = stack.last_mut() {
            if top.scope_id == scope_id {
                top.value = value;
                return;
            }
        }
        stack.push(CounterEntry { value, scope_id });
        self.undo_log.push(name.clone());
    }

    fn set(&mut self, name: &Atom, value: i32, scope_id: usize, min_scope: usize) {
        let stack = self.stacks.entry(name.clone()).or_default();
        if let Some(top) = stack.last_mut().filter(|e| e.scope_id >= min_scope) {
            top.value = value;
        } else {
            stack.push(CounterEntry { value, scope_id });
            self.undo_log.push(name.clone());
        }
    }

    fn increment(&mut self, name: &Atom, delta: i32, scope_id: usize, min_scope: usize) {
        let stack = self.stacks.entry(name.clone()).or_default();
        if let Some(top) = stack.last_mut().filter(|e| e.scope_id >= min_scope) {
            top.value = top.value.saturating_add(delta);
        } else {
            stack.push(CounterEntry {
                value: delta,
                scope_id,
            });
            self.undo_log.push(name.clone());
        }
    }

    fn apply_style(&mut self, counters: &CountersStruct, scope_id: usize, min_scope: usize) {
        for pair in counters.counter_reset.iter() {
            let value = if pair.is_reversed && pair.value == i32::MIN {
                0
            } else {
                pair.value
            };
            self.reset(&pair.name.0, value, scope_id);
        }
        for pair in counters.counter_set.iter() {
            self.set(&pair.name.0, pair.value, scope_id, min_scope);
        }
        for pair in counters.counter_increment.iter() {
            self.increment(&pair.name.0, pair.value, scope_id, min_scope);
        }
    }

    fn value(&self, name: &Atom) -> Option<i32> {
        self.stacks.get(name)?.last().map(|entry| entry.value)
    }

    fn values(&self, name: &Atom) -> Option<&[CounterEntry]> {
        let stack = self.stacks.get(name)?;
        (!stack.is_empty()).then_some(stack.as_slice())
    }
}

#[inline]
pub(crate) fn content_has_counters(content: &Content) -> bool {
    match content {
        Content::Items(item_data) => item_data.items[..item_data.alt_start]
            .iter()
            .any(|item| matches!(item, ContentItem::Counter(..) | ContentItem::Counters(..))),
        _ => false,
    }
}

#[inline]
pub(crate) fn style_uses_counters(style: &ComputedValues) -> bool {
    let counters = style.get_counters();
    !counters.counter_reset.is_empty()
        || !counters.counter_set.is_empty()
        || !counters.counter_increment.is_empty()
        || content_has_counters(&counters.content)
}

#[inline]
pub(crate) fn element_styles_use_counters(styles: &ElementStyles) -> bool {
    if styles
        .get_primary()
        .is_some_and(|style| style_uses_counters(style))
    {
        return true;
    }
    if let Some(pseudos) = styles.pseudos.as_optional_array() {
        for style in pseudos.iter().flatten() {
            if style_uses_counters(style) {
                return true;
            }
        }
    }
    false
}

pub(crate) fn evaluate_content_text(
    style: &ComputedValues,
    counters: Option<&CounterState>,
) -> Option<String> {
    match &style.get_counters().content {
        Content::Items(item_data) => {
            let items = &item_data.items[..item_data.alt_start];
            let mut text = String::new();
            let mut has_content = false;
            for item in items {
                match item {
                    ContentItem::String(owned_str) => {
                        text.push_str(owned_str);
                        has_content = true;
                    }
                    ContentItem::Counter(name, counter_style) => {
                        let value = counters.and_then(|c| c.value(&name.0)).unwrap_or(0);
                        format_counter(value, counter_style, &mut text);
                        has_content = true;
                    }
                    ContentItem::Counters(name, sep, counter_style) => {
                        if let Some(entries) = counters.and_then(|c| c.values(&name.0)) {
                            for (i, entry) in entries.iter().enumerate() {
                                if i > 0 {
                                    text.push_str(sep);
                                }
                                format_counter(entry.value, counter_style, &mut text);
                            }
                        } else {
                            format_counter(0, counter_style, &mut text);
                        }
                        has_content = true;
                    }
                    _ => {}
                }
            }
            has_content.then_some(text)
        }
        _ => None,
    }
}

fn format_counter(value: i32, style: &CounterStyle, out: &mut String) {
    match style {
        CounterStyle::None => {}
        CounterStyle::String(s) => out.push_str(s.as_ref()),
        CounterStyle::Name(name) => match name.0.as_ref() {
            "decimal" => {
                let _ = write!(out, "{value}");
            }
            "decimal-leading-zero" => {
                if value < 0 {
                    let abs = value.unsigned_abs();
                    if abs < 10 {
                        let _ = write!(out, "-0{abs}");
                    } else {
                        let _ = write!(out, "-{abs}");
                    }
                } else if value < 10 {
                    let _ = write!(out, "0{value}");
                } else {
                    let _ = write!(out, "{value}");
                }
            }
            "lower-alpha" | "lower-latin" => format_ascii_alphabetic(value, b'a', out),
            "upper-alpha" | "upper-latin" => format_ascii_alphabetic(value, b'A', out),
            "lower-greek" => format_char_alphabetic(value, &LOWER_GREEK, out),
            "lower-roman" => format_roman(value, &LOWER_ROMAN, out),
            "upper-roman" => format_roman(value, &UPPER_ROMAN, out),
            "cjk-decimal" => format_cjk_decimal(value, out),
            "disc" => out.push('•'),
            "circle" => out.push('◦'),
            "square" => out.push('▪'),
            "disclosure-open" => out.push('▾'),
            "disclosure-closed" => out.push('▸'),
            _ => {
                let _ = write!(out, "{value}");
            }
        },
        CounterStyle::Symbols { ty, symbols } => format_symbols(value, *ty, &symbols.0, out),
    }
}

fn format_ascii_alphabetic(value: i32, base: u8, out: &mut String) {
    if value <= 0 {
        let _ = write!(out, "{value}");
        return;
    }
    let mut n = value as u32;
    let mut buf = [0u8; 8];
    let mut len = 0;
    while n > 0 {
        n -= 1;
        buf[len] = base + (n % 26) as u8;
        len += 1;
        n /= 26;
    }
    for &byte in buf[..len].iter().rev() {
        out.push(byte as char);
    }
}

fn format_char_alphabetic(value: i32, alphabet: &[char], out: &mut String) {
    if value <= 0 || alphabet.is_empty() {
        let _ = write!(out, "{value}");
        return;
    }
    let base = alphabet.len() as u32;
    let mut n = value as u32;
    let mut buf = Vec::new();
    while n > 0 {
        n -= 1;
        buf.push(alphabet[(n % base) as usize]);
        n /= base;
    }
    for ch in buf.into_iter().rev() {
        out.push(ch);
    }
}

fn format_roman(value: i32, table: &[(i32, &str)], out: &mut String) {
    if !(1..=3999).contains(&value) {
        let _ = write!(out, "{value}");
        return;
    }
    let mut rem = value;
    for &(unit, sym) in table {
        while rem >= unit {
            out.push_str(sym);
            rem -= unit;
        }
    }
}

fn format_cjk_decimal(value: i32, out: &mut String) {
    if value < 0 {
        let _ = write!(out, "{value}");
        return;
    }
    if value == 0 {
        out.push(CJK_DIGITS[0]);
        return;
    }
    let mut n = value as u32;
    let mut buf = Vec::new();
    while n > 0 {
        buf.push(CJK_DIGITS[(n % 10) as usize]);
        n /= 10;
    }
    for ch in buf.into_iter().rev() {
        out.push(ch);
    }
}

fn symbol_str(symbol: &Symbol) -> &str {
    match symbol {
        Symbol::String(s) => s.as_ref(),
        Symbol::Ident(id) => id.0.as_ref(),
    }
}

fn format_symbols(value: i32, ty: SymbolsType, symbols: &[Symbol], out: &mut String) {
    let n = symbols.len();
    if n == 0 {
        let _ = write!(out, "{value}");
        return;
    }
    match ty {
        SymbolsType::Cyclic => {
            let idx = (value as i64 - 1).rem_euclid(n as i64) as usize;
            out.push_str(symbol_str(&symbols[idx]));
        }
        SymbolsType::Fixed => {
            if value >= 1 && (value as usize) <= n {
                out.push_str(symbol_str(&symbols[(value - 1) as usize]));
            } else {
                let _ = write!(out, "{value}");
            }
        }
        SymbolsType::Symbolic => {
            if value <= 0 {
                let _ = write!(out, "{value}");
                return;
            }
            let zero_based = value - 1;
            let count = zero_based / n as i32 + 1;
            if count > MAX_SYMBOLIC_REPEATS {
                let _ = write!(out, "{value}");
                return;
            }
            let sym = symbol_str(&symbols[(zero_based % n as i32) as usize]);
            for _ in 0..count {
                out.push_str(sym);
            }
        }
        SymbolsType::Alphabetic => {
            if value <= 0 || n < 2 {
                let _ = write!(out, "{value}");
                return;
            }
            let base = n as u32;
            let mut rem = value as u32;
            let mut indices = Vec::new();
            while rem > 0 {
                rem -= 1;
                indices.push((rem % base) as usize);
                rem /= base;
            }
            for idx in indices.into_iter().rev() {
                out.push_str(symbol_str(&symbols[idx]));
            }
        }
        SymbolsType::Numeric => {
            if n < 2 {
                let _ = write!(out, "{value}");
                return;
            }
            if value < 0 {
                out.push('-');
            }
            let mut rem = value.unsigned_abs();
            if rem == 0 {
                out.push_str(symbol_str(&symbols[0]));
                return;
            }
            let base = n as u32;
            let mut indices = Vec::new();
            while rem > 0 {
                indices.push((rem % base) as usize);
                rem /= base;
            }
            for idx in indices.into_iter().rev() {
                out.push_str(symbol_str(&symbols[idx]));
            }
        }
    }
}

impl BaseDocument {
    pub(crate) fn resolve_counters(&mut self) {
        if !self.flags.contains(DocumentFlags::HAS_COUNTERS) {
            return;
        }

        let root_id = self.root_element().id;
        let needs_eval = self.flags.contains(DocumentFlags::COUNTERS_DIRTY)
            || !self.incremental_layout
            || self.nodes[root_id].has_damaged_descendants()
            || self.nodes[root_id].damage().is_some_and(|d| !d.is_empty());
        self.flags.remove(DocumentFlags::COUNTERS_DIRTY);
        if !needs_eval {
            return;
        }

        let mut state = CounterState::default();
        let mut any_counter_seen = false;
        let mut new_content = HashMap::new();
        let root_scope = state.alloc_scope();

        self.visit_counters(
            root_id,
            &mut state,
            root_scope,
            0,
            &mut any_counter_seen,
            &mut new_content,
        );

        if !any_counter_seen {
            self.flags.remove(DocumentFlags::HAS_COUNTERS);
            self.counter_content.clear();
        } else {
            self.counter_content = new_content;
        }
    }

    fn visit_counters(
        &mut self,
        node_id: NodeId,
        state: &mut CounterState,
        scope_id: usize,
        min_scope: usize,
        any_counter_seen: &mut bool,
        new_content: &mut HashMap<(NodeId, u8), String>,
    ) {
        let (primary, before_style, after_style) = {
            let node = &self.nodes[node_id];
            let Some(style_data) = node.try_stylo_element_data().and_then(|s| s.get()) else {
                return;
            };
            let Some(primary) = style_data.styles.get_primary() else {
                return;
            };
            if primary.get_box().display.is_none() {
                return;
            }
            let (before, after) = match style_data.styles.pseudos.as_optional_array() {
                Some(arr) => (
                    arr[BEFORE_PSEUDO_IDX].clone(),
                    arr[AFTER_PSEUDO_IDX].clone(),
                ),
                None => (None, None),
            };
            (primary.clone(), before, after)
        };

        let is_contents = primary.get_box().display.is_contents();
        let (child_undo_mark, child_scope, child_min_scope) = if is_contents {
            (None, scope_id, min_scope)
        } else {
            let counters = primary.get_counters();
            if !counters.counter_reset.is_empty()
                || !counters.counter_set.is_empty()
                || !counters.counter_increment.is_empty()
            {
                *any_counter_seen = true;
                state.apply_style(counters, scope_id, min_scope);
            }

            let mark = state.undo_mark();
            let child_scope = state.alloc_scope();
            let child_min_scope = if primary
                .get_box()
                .slow_clone_contain()
                .contains(Contain::STYLE)
            {
                child_scope
            } else {
                min_scope
            };
            (Some(mark), child_scope, child_min_scope)
        };

        if let Some(before_style) = before_style {
            self.evaluate_pseudo_counters(
                node_id,
                BEFORE_PSEUDO_IDX,
                &before_style,
                state,
                child_scope,
                child_min_scope,
                any_counter_seen,
                new_content,
            );
        }

        let child_count = self.nodes[node_id].children.len();
        for i in 0..child_count {
            let child_id = self.nodes[node_id].children[i];
            self.visit_counters(
                child_id,
                state,
                child_scope,
                child_min_scope,
                any_counter_seen,
                new_content,
            );
        }

        if let Some(after_style) = after_style {
            self.evaluate_pseudo_counters(
                node_id,
                AFTER_PSEUDO_IDX,
                &after_style,
                state,
                child_scope,
                child_min_scope,
                any_counter_seen,
                new_content,
            );
        }

        if let Some(mark) = child_undo_mark {
            state.unwind(mark);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_pseudo_counters(
        &mut self,
        owner_id: NodeId,
        pseudo_idx: usize,
        pe_style: &ComputedValues,
        state: &mut CounterState,
        scope_id: usize,
        min_scope: usize,
        any_counter_seen: &mut bool,
        new_content: &mut HashMap<(NodeId, u8), String>,
    ) {
        if pe_style.get_box().display.is_none() || pe_style.ineffective_content_property() {
            return;
        }

        let counters = pe_style.get_counters();
        let has_counter_ops = !counters.counter_reset.is_empty()
            || !counters.counter_set.is_empty()
            || !counters.counter_increment.is_empty();
        let has_counter_content = content_has_counters(&counters.content);

        if !has_counter_ops && !has_counter_content {
            return;
        }
        *any_counter_seen = true;

        if has_counter_ops && !pe_style.get_box().display.is_contents() {
            state.apply_style(counters, scope_id, min_scope);
        }

        if has_counter_content {
            if let Some(resolved_text) = evaluate_content_text(pe_style, Some(state)) {
                if let Some(pe_node_id) = self.nodes[owner_id].pe_by_index(pseudo_idx) {
                    self.sync_pseudo_counter_text(owner_id, pe_node_id, &resolved_text);
                }
                new_content.insert((owner_id, pseudo_idx as u8), resolved_text);
            }
        }
    }

    fn sync_pseudo_counter_text(&mut self, owner_id: NodeId, pe_node_id: NodeId, new_text: &str) {
        let existing_text_node_id = self.nodes[pe_node_id]
            .children
            .first()
            .copied()
            .filter(|&child_id| self.nodes[child_id].is_text_node());

        match existing_text_node_id {
            Some(text_node_id) => {
                let text_data = self.nodes[text_node_id].text_data_mut().unwrap();
                if text_data.content != new_text {
                    text_data.content.clear();
                    text_data.content.push_str(new_text);
                    self.nodes[pe_node_id].insert_damage(ALL_DAMAGE);
                    self.nodes[owner_id].insert_damage(ALL_DAMAGE);
                }
            }
            None => {
                let text_node_id = self.create_text_node(new_text);
                self.nodes[text_node_id].parent = Some(pe_node_id);
                self.nodes[pe_node_id].children.push(text_node_id);
                self.nodes[pe_node_id].insert_damage(ALL_DAMAGE);
                self.nodes[owner_id].insert_damage(ALL_DAMAGE);
            }
        }
    }
}
