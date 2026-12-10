use super::*;
use crate::bq::meta::{quote_ident, quote_literal};

pub(crate) const PARTITION_DATE: &str = "_PARTITIONDATE";
pub(crate) const PARTITION_TIME: &str = "_PARTITIONTIME";
pub(crate) const DML_ORIGINAL_PARTITION_TIME: &str = "$floci_original_partition_time";
pub(crate) const DML_ORIGINAL_UNPARTITIONED: &str = "$floci_original_unpartitioned";

pub(crate) static VALUE_ENDING_KEYWORDS: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| ["END", "NULL", "TRUE", "FALSE"].into_iter().collect());

pub(crate) static INTERVAL_PARTS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    [
        "YEAR",
        "QUARTER",
        "MONTH",
        "WEEK",
        "DAY",
        "HOUR",
        "MINUTE",
        "SECOND",
        "MILLISECOND",
        "MICROSECOND",
    ]
    .into_iter()
    .collect()
});

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UsingProjection {
    pub(crate) name: String,
    pub(crate) sources: Vec<ProjectionSource>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProjectionSource {
    pub(crate) alias: Option<String>,
    pub(crate) direct_table: bool,
    pub(crate) wildcard_table: bool,
    pub(crate) struct_alias_collision: bool,
    pub(crate) next_token: i32,
    pub(crate) offset_value_column: Option<String>,
    pub(crate) start_token: i32,
}

#[derive(Debug, Clone)]
pub(crate) struct SourceAlias {
    pub(crate) name: Option<String>,
    pub(crate) next_token: i32,
}

fn is_named(t: &Tok) -> bool {
    t.kind == Kind::Ident || t.kind == Kind::Qident
}

fn distinct(names: Vec<String>) -> Vec<String> {
    names
        .into_iter()
        .collect::<IndexSet<String>>()
        .into_iter()
        .collect()
}

fn info_is_view(name: &str) -> bool {
    matches!(
        name,
        "SCHEMATA"
            | "TABLES"
            | "COLUMNS"
            | "COLUMN_FIELD_PATHS"
            | "TABLE_OPTIONS"
            | "VIEWS"
            | "PARTITIONS"
    )
}

fn info_region_only(view: &str) -> bool {
    view == "SCHEMATA"
}

fn info_dataset_only(view: &str) -> bool {
    view == "PARTITIONS"
}

impl<'a> Translator<'a> {
    fn t7(&self, i: i32) -> Tok {
        self.tokens[i as usize].clone()
    }

    fn index_of7(&self, token: &Tok) -> i32 {
        self.tokens
            .iter()
            .position(|t| Rc::ptr_eq(t, token))
            .map_or(-1, |p| p as i32)
    }

    pub(crate) fn collect_cte_names(&mut self) -> Res<()> {
        let mut i = 0;
        while i < self.tokens.len() as i32 {
            if self.t7(i).is_keyword("WITH") {
                self.collect_cte_names_at(i)?;
            }
            i += 1;
        }
        Ok(())
    }

    pub(crate) fn collect_cte_names_at(&mut self, with: i32) -> Res<()> {
        let scope_end = self.cte_scope_end(with)?;
        let mut i = self.next_significant(with + 1, scope_end);
        if i >= 0 && self.t7(i).is_keyword("RECURSIVE") {
            i = self.next_significant(i + 1, scope_end);
        }
        while i >= 0 {
            let name = self.t7(i);
            if name.kind != Kind::Ident && name.kind != Kind::Qident {
                return Ok(());
            }
            i = self.next_significant(i + 1, scope_end);
            if i < 0 || !self.t7(i).is_keyword("AS") {
                return Ok(());
            }
            i = self.next_significant(i + 1, scope_end);
            if i < 0 || !self.t7(i).is_punct("(") {
                return Ok(());
            }
            let close = self.matching_paren(i)?;
            let end = if scope_end < self.tokens.len() as i32 {
                Some(self.t7(scope_end))
            } else {
                None
            };
            self.cte_scopes.push(CteScope {
                name: name.identifier_text().to_lowercase(),
                start: self.t7(with),
                end,
            });
            i = self.next_significant(close + 1, scope_end);
            if i < 0 || !self.t7(i).is_punct(",") {
                return Ok(());
            }
            i = self.next_significant(i + 1, scope_end);
        }
        Ok(())
    }

    pub(crate) fn cte_scope_end(&mut self, with: i32) -> Res<i32> {
        let mut open_parens: Vec<i32> = Vec::new();
        for i in 0..with {
            if self.t7(i).is_punct("(") {
                open_parens.push(i);
            } else if self.t7(i).is_punct(")") {
                open_parens.pop().expect("NoSuchElementException");
            }
        }
        match open_parens.last() {
            None => Ok(self.tokens.len() as i32),
            Some(&open) => self.matching_paren(open),
        }
    }

    pub(crate) fn cte_visible_at(&mut self, name: &str, position: i32) -> bool {
        let normalized = name.to_lowercase();
        self.cte_scopes.iter().any(|scope| {
            let start = self.index_of7(&scope.start);
            let end = match &scope.end {
                None => self.tokens.len() as i32,
                Some(e) => self.index_of7(e),
            };
            scope.name == normalized && start < position && position < end
        })
    }

    pub(crate) fn quote_implicit_select_aliases(&mut self) {
        let mut select = 0;
        while select < self.tokens.len() as i32 {
            if self.t7(select).is_keyword("SELECT") {
                self.quote_implicit_aliases(select);
            }
            select += 1;
        }
    }

    pub(crate) fn quote_implicit_aliases(&mut self, select: i32) {
        let mut first = self.next_significant(select + 1, self.tokens.len() as i32);
        while first >= 0
            && (self.t7(first).is_keyword("DISTINCT") || self.t7(first).is_keyword("ALL"))
        {
            first = self.next_significant(first + 1, self.tokens.len() as i32);
        }
        if first < 0 || self.t7(first).is_keyword("AS") {
            return;
        }
        let mut depth = 0;
        let mut angles = 0;
        let mut item_start = first;
        let mut i = first;
        while i <= self.tokens.len() as i32 {
            let t = if i < self.tokens.len() as i32 {
                Some(self.t7(i))
            } else {
                None
            };
            let item_ends = match &t {
                None => true,
                Some(t) => {
                    depth == 0
                        && angles == 0
                        && (t.is_punct(",")
                            || t.is_punct(")")
                            || (t.kind == Kind::Ident
                                && (self.is_from_clause(i)
                                    || CLAUSE_END_KEYWORDS.contains(t.upper().as_str()))
                                && !self.follows_star(i)))
                }
            };
            if item_ends {
                self.quote_implicit_alias(item_start, i);
                if t.as_ref().is_none_or(|t| !t.is_punct(",")) {
                    return;
                }
                item_start = i + 1;
            } else {
                let t = t.expect("non-null token");
                if t.is_punct("(") || t.is_punct("[") || t.is_punct("{") {
                    depth += 1;
                } else if t.is_punct(")") || t.is_punct("]") || t.is_punct("}") {
                    depth -= 1;
                } else if depth == 0 && t.is_punct("<") && self.opens_type_arguments(i, angles) {
                    angles += 1;
                } else if depth == 0 && angles > 0 && t.is_punct(">") {
                    angles -= 1;
                } else if depth == 0 && angles > 0 && t.is_punct(">>") {
                    angles = 0.max(angles - 2);
                }
            }
            i += 1;
        }
    }

    pub(crate) fn follows_star(&mut self, index: i32) -> bool {
        let mut previous = index - 1;
        while previous >= 0 && self.t7(previous).kind == Kind::Space {
            previous -= 1;
        }
        previous >= 0 && self.t7(previous).is_punct("*") && self.t7(index).is_keyword("EXCEPT")
    }

    pub(crate) fn quote_implicit_alias(&mut self, start: i32, end: i32) {
        let mut alias = -1;
        for i in start..end {
            if self.t7(i).kind != Kind::Space {
                alias = i;
            }
        }
        if alias < 0
            || self.t7(alias).kind != Kind::Ident
            || GOOGLESQL_RESERVED.contains(self.t7(alias).upper().as_str())
            || !ends_with_implicit_alias(&self.significant_2(start, end))
        {
            return;
        }
        let last = self.t7(alias);
        let a = alias as usize;
        self.tokens[a] = Token::new(
            Kind::Qident,
            format!("`{}`", last.text),
            Some(last.text.clone()),
        );
        self.tokens
            .insert(a, Token::new(Kind::Space, " ", Some(" ".to_string())));
        self.tokens
            .insert(a, Token::new(Kind::Ident, "AS", Some("AS".to_string())));
    }

    pub(crate) fn name_anonymous_columns(&mut self) {
        let outermost = self.first_top_level_select();
        if outermost < 0 {
            return;
        }
        let mut outer_depth = 0;
        for i in 0..outermost {
            if self.t7(i).is_punct("(") {
                outer_depth += 1;
            } else if self.t7(i).is_punct(")") {
                outer_depth -= 1;
            }
        }
        let mut selects: Vec<i32> = Vec::new();
        let mut depth = 0;
        for i in 0..self.tokens.len() as i32 {
            let t = self.t7(i);
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if t.is_keyword("SELECT") && (i == outermost || depth > outer_depth) {
                selects.push(i);
            }
        }
        for k in (0..selects.len()).rev() {
            let select = selects[k];
            let Some(items) = self.select_items(select) else {
                continue;
            };
            let positional =
                select != outermost || items.iter().any(|item| self.expands_star(item));
            let mut anonymous: Vec<[i32; 2]> = Vec::new();
            for (position, item) in items.iter().enumerate() {
                if self.needs_generated_name(item[0], item[1]) {
                    let mut last = item[1] - 1;
                    while self.t7(last).kind == Kind::Space {
                        last -= 1;
                    }
                    anonymous.push([last + 1, position as i32 + 1]);
                }
            }
            let mut generated: Vec<String> = Vec::new();
            if !positional {
                let mut taken: IndexSet<String> = IndexSet::new();
                for item in &items {
                    let name = if self.needs_generated_name(item[0], item[1]) {
                        None
                    } else {
                        self.output_name(item[0], item[1])
                    };
                    if let Some(name) = name {
                        taken.insert(name);
                    }
                }
                let mut next = 0;
                for _ in 0..anonymous.len() {
                    while taken.contains(&format!("f{next}_")) {
                        next += 1;
                    }
                    generated.push(format!("f{next}_"));
                    next += 1;
                }
            }
            for n in (0..anonymous.len()).rev() {
                let alias = if positional {
                    format!(" AS {}", quote_ident(&format!("$col{}", anonymous[n][1])))
                } else {
                    format!(" AS {}", generated[n])
                };
                self.tokens
                    .insert(anonymous[n][0] as usize, Token::raw(alias));
            }
        }
    }

    pub(crate) fn output_name(&mut self, start: i32, end: i32) -> Option<String> {
        self.output_name_text(start, end)
            .map(|name| name.to_lowercase())
    }

    pub(crate) fn output_name_text(&mut self, start: i32, end: i32) -> Option<String> {
        let item = self.significant_2(start, end);
        if item.is_empty() {
            return None;
        }
        let path = parenthesized_path(&item);
        let last = match &path {
            Some(p) => p.last().expect("NoSuchElementException").clone(),
            None => item.last().expect("NoSuchElementException").clone(),
        };
        if last.kind == Kind::Raw {
            let text = jtrim(&last.text);
            if jlen(text) >= 3 && equals_ignore_case(&jsub(text, 0, 3), "AS ") {
                return Some(unquote_alias(jtrim(&jsub_from(text, 3))));
            }
            return None;
        }
        if last.kind != Kind::Ident && last.kind != Kind::Qident {
            return None;
        }
        let name = last.identifier_text();
        Some(jsub_from(name, jlast_index_of(name, ".") + 1))
    }

    pub(crate) fn expands_star(&mut self, item: &[i32]) -> bool {
        let significant = self.significant_2(item[0], item[1]);
        for k in 0..significant.len() {
            if significant[k].is_punct("*")
                && (k == significant.len() - 1
                    || significant[k + 1].is_keyword("EXCEPT")
                    || significant[k + 1].is_keyword("REPLACE"))
            {
                return true;
            }
        }
        false
    }

    pub(crate) fn select_items(&mut self, select: i32) -> Option<Vec<Vec<i32>>> {
        let mut start = select + 1;
        let mut first = self.next_significant(start, self.tokens.len() as i32);
        while first >= 0
            && (self.t7(first).is_keyword("DISTINCT") || self.t7(first).is_keyword("ALL"))
        {
            start = first + 1;
            first = self.next_significant(start, self.tokens.len() as i32);
        }
        if first >= 0 && self.t7(first).is_keyword("AS") {
            return None;
        }
        let mut end = start;
        let mut depth = 0;
        let mut angles = 0;
        let mut items: Vec<Vec<i32>> = Vec::new();
        let mut item_start = start;
        while end < self.tokens.len() as i32 {
            let t = self.t7(end);
            if t.is_punct("(") || t.is_punct("[") || t.is_punct("{") {
                depth += 1;
            } else if t.is_punct(")") || t.is_punct("]") || t.is_punct("}") {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            } else if depth == 0 && t.is_punct("<") && self.opens_type_arguments(end, angles) {
                angles += 1;
            } else if depth == 0 && angles > 0 && t.is_punct(">") {
                angles -= 1;
            } else if depth == 0 && angles > 0 && t.is_punct(">>") {
                angles = 0.max(angles - 2);
            } else if depth == 0 && angles == 0 && t.is_punct(",") {
                items.push(vec![item_start, end]);
                item_start = end + 1;
            } else if depth == 0
                && angles == 0
                && t.kind == Kind::Ident
                && (self.is_from_clause(end) || CLAUSE_END_KEYWORDS.contains(t.upper().as_str()))
                && !self.follows_star(end)
            {
                break;
            }
            end += 1;
        }
        items.push(vec![item_start, end]);
        Some(items)
    }

    pub(crate) fn first_top_level_select(&mut self) -> i32 {
        let mut base = 0;
        let mut first = self.next_significant(0, self.tokens.len() as i32);
        while first >= 0 && self.t7(first).is_punct("(") {
            base += 1;
            first = self.next_significant(first + 1, self.tokens.len() as i32);
        }
        let mut depth = 0;
        for i in 0..self.tokens.len() as i32 {
            let t = self.t7(i);
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if t.is_keyword("SELECT") && depth == base {
                return i;
            }
        }
        -1
    }

    pub(crate) fn needs_generated_name(&mut self, start: i32, end: i32) -> bool {
        let item = self.significant_2(start, end);
        if item.is_empty()
            || item.last().expect("NoSuchElementException").is_punct("*")
            || parenthesized_path(&item).is_some()
        {
            return false;
        }
        let mut k = 0;
        while k + 1 < item.len() {
            if item[k].is_punct("*")
                && (item[k + 1].is_keyword("EXCEPT") || item[k + 1].is_keyword("REPLACE"))
            {
                return false;
            }
            k += 1;
        }
        if item.len() >= 2
            && ((is_name(&item[item.len() - 1]) && item[item.len() - 2].is_keyword("AS"))
                || ends_with_implicit_alias(&item))
        {
            return false;
        }
        true
    }

    pub(crate) fn replacement_star_exclusion(&mut self) -> Res<Option<String>> {
        let select = self.first_top_level_select();
        if select < 0 {
            return Ok(None);
        }
        let Some(items) = self.select_items(select) else {
            return Ok(None);
        };
        if items.len() != 1 {
            return Ok(None);
        }
        let item = items[0].clone();
        for i in item[0]..item[1] {
            if !self.t7(i).is_punct("*") {
                continue;
            }
            let mut next = self.next_significant(i + 1, item[1]);
            if next >= 0 && self.t7(next).is_keyword("EXCEPT") {
                let open = self.next_significant(next + 1, item[1]);
                next = if open >= 0 && self.t7(open).is_punct("(") {
                    let close = self.matching_paren(open)?;
                    self.next_significant(close + 1, item[1])
                } else {
                    -1
                };
            }
            if next >= 0 && self.t7(next).is_keyword("REPLACE") {
                return if self.replacement_star_is_locally_filtered(i)? {
                    Ok(None)
                } else {
                    self.projection_star_exclusion(i)
                };
            }
        }
        Ok(None)
    }

    pub(crate) fn replacement_star_is_locally_filtered(&mut self, star: i32) -> Res<bool> {
        for source in self.projection_sources_for_star(star)? {
            if !source.direct_table {
                continue;
            }
            let r = self.projection_source_table(source.start_token)?;
            if source.wildcard_table {
                return Ok(false);
            }
            match r {
                None => return Ok(false),
                Some(r) => {
                    if (self.columns_of)(&r).is_none() {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    pub(crate) fn significant_2(&mut self, start: i32, end: i32) -> Vec<Tok> {
        let mut out = Vec::new();
        for i in start..end {
            if self.t7(i).kind != Kind::Space {
                out.push(self.t7(i));
            }
        }
        out
    }
}

pub(crate) fn unquote_alias(alias: &str) -> String {
    if jlen(alias) >= 2 && alias.starts_with('"') && alias.ends_with('"') {
        return jsub(alias, 1, jlen(alias) - 1).replace("\"\"", "\"");
    }
    if jlen(alias) >= 2 && alias.starts_with('`') && alias.ends_with('`') {
        return jsub(alias, 1, jlen(alias) - 1);
    }
    alias.to_string()
}

pub(crate) fn parenthesized_path(item: &[Tok]) -> Option<Vec<Tok>> {
    let mut candidate = item;
    while candidate.len() >= 3 && encloses_entire_item(candidate) {
        candidate = &candidate[1..candidate.len() - 1];
    }
    if is_path(candidate) {
        Some(candidate.to_vec())
    } else {
        None
    }
}

pub(crate) fn encloses_entire_item(item: &[Tok]) -> bool {
    if !item.first().expect("NoSuchElementException").is_punct("(")
        || !item.last().expect("NoSuchElementException").is_punct(")")
    {
        return false;
    }
    let mut depth = 0;
    for i in 0..item.len() {
        if item[i].is_punct("(") {
            depth += 1;
        } else if item[i].is_punct(")") {
            depth -= 1;
            if depth == 0 && i < item.len() - 1 {
                return false;
            }
        }
    }
    depth == 0
}

pub(crate) fn is_name(t: &Tok) -> bool {
    t.kind == Kind::Qident
        || (t.kind == Kind::Ident && !NON_ALIAS_KEYWORDS.contains(t.upper().as_str()))
}

pub(crate) fn ends_with_implicit_alias(item: &[Tok]) -> bool {
    if item.len() < 2 {
        return false;
    }
    let previous = &item[item.len() - 2];
    if !is_name(&item[item.len() - 1])
        || !is_aliasable(previous)
        || (previous.kind == Kind::Ident
            && NON_ALIAS_KEYWORDS.contains(previous.upper().as_str())
            && !VALUE_ENDING_KEYWORDS.contains(previous.upper().as_str()))
    {
        return false;
    }
    !ends_inside_interval(item)
}

pub(crate) fn ends_inside_interval(item: &[Tok]) -> bool {
    for k in 0..item.len() {
        if item[k].is_keyword("INTERVAL") && interval_end(item, k as i32) >= item.len() as i32 - 1 {
            return true;
        }
    }
    false
}

pub(crate) fn interval_end(sig: &[Tok], start: i32) -> i32 {
    let mut depth = 0;
    let n = sig.len() as i32;
    for i in (start + 1)..n {
        let t = &sig[i as usize];
        if depth == 0 && t.is_keyword("INTERVAL") {
            return -1;
        } else if t.is_punct("(") || t.is_punct("[") {
            depth += 1;
        } else if t.is_punct(")") || t.is_punct("]") {
            depth -= 1;
            if depth < 0 {
                return -1;
            }
        } else if depth == 0
            && i > start + 1
            && is_interval_part(t)
            && ends_operand_1b(&sig[(i - 1) as usize])
        {
            return if i + 2 < n
                && sig[(i + 1) as usize].is_keyword("TO")
                && is_interval_part(&sig[(i + 2) as usize])
            {
                i + 2
            } else {
                i
            };
        } else if depth == 0
            && (t.is_punct(",")
                || t.is_keyword("FROM")
                || (t.kind == Kind::Ident && CLAUSE_END_KEYWORDS.contains(t.upper().as_str())))
        {
            return -1;
        }
    }
    -1
}

pub(crate) fn ends_operand_1b(t: &Tok) -> bool {
    t.kind == Kind::Number
        || t.kind == Kind::String
        || t.kind == Kind::Qident
        || t.kind == Kind::NamedParam
        || t.kind == Kind::PositionalParam
        || t.is_punct(")")
        || t.is_punct("]")
        || t.is_keyword("END")
        || (t.kind == Kind::Ident && !NON_ALIAS_KEYWORDS.contains(t.upper().as_str()))
}

pub(crate) fn is_interval_part(t: &Tok) -> bool {
    t.kind == Kind::Ident && INTERVAL_PARTS.contains(t.upper().as_str())
}

pub(crate) fn closing_paren(item: &[Tok], open: i32) -> i32 {
    let mut depth = 0;
    for i in open..item.len() as i32 {
        if item[i as usize].is_punct("(") {
            depth += 1;
        } else if item[i as usize].is_punct(")") {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
    }
    item.len() as i32 - 1
}

pub(crate) fn is_aliasable(before_last: &Tok) -> bool {
    before_last.kind == Kind::Ident
        || before_last.kind == Kind::Qident
        || before_last.is_punct(")")
        || before_last.is_punct("]")
        || before_last.is_punct("}")
        || before_last.kind == Kind::String
        || before_last.kind == Kind::Number
        || before_last.kind == Kind::NamedParam
        || before_last.kind == Kind::PositionalParam
}

pub(crate) fn is_path(item: &[Tok]) -> bool {
    for (i, t) in item.iter().enumerate() {
        let name_slot = i % 2 == 0;
        if name_slot
            && !(t.kind == Kind::Qident
                || (t.kind == Kind::Ident && !NON_ALIAS_KEYWORDS.contains(t.upper().as_str())))
        {
            return false;
        }
        if !name_slot && !t.is_punct(".") {
            return false;
        }
    }
    item.len() % 2 == 1
}

pub(crate) fn is_star_projection(item: &[Tok]) -> bool {
    for i in 0..item.len() {
        if !item[i].is_punct("*") {
            continue;
        }
        if i == 0
            || item[i - 1].is_punct(".")
            || (i + 1 < item.len()
                && (item[i + 1].is_keyword("EXCEPT") || item[i + 1].is_keyword("REPLACE")))
        {
            return true;
        }
    }
    false
}

impl<'a> Translator<'a> {
    pub(crate) fn explicit_join_follows(&mut self, from: i32, end: i32) -> Res<bool> {
        let mut i = from;
        while i < end {
            let t = self.t7(i);
            if t.is_punct("(") {
                i = self.matching_paren(i)?;
            } else if t.is_punct(",")
                || t.is_punct(";")
                || t.is_punct(")")
                || t.kind == Kind::Ident && CLAUSE_END_KEYWORDS.contains(t.upper().as_str())
            {
                return Ok(false);
            } else if t.is_keyword("JOIN") {
                return Ok(true);
            }
            i += 1;
        }
        Ok(false)
    }

    pub(crate) fn render(&mut self, start: i32, end: i32) -> Res<String> {
        let mut out = String::new();
        let mut in_from = false;
        let mut expect_table = false;
        let mut range_variables: IndexSet<String> = IndexSet::new();

        let mut i = start;
        while i < end {
            let t = self.t7(i);
            match t.kind {
                Kind::Space | Kind::Raw => {
                    out.push_str(&t.text);
                    i += 1;
                    continue;
                }
                Kind::String => {
                    out.push_str(&quote_literal(t.val()));
                    i += 1;
                    continue;
                }
                Kind::Bytes => {
                    out.push_str("from_hex(");
                    out.push_str(&quote_literal(&bytes_hex(t.val())?));
                    out.push(')');
                    i += 1;
                    continue;
                }
                Kind::NamedParam => {
                    out.push_str(&self.parameters.named(t.val())?);
                    i += 1;
                    continue;
                }
                Kind::PositionalParam => {
                    out.push_str(t.value.as_deref().unwrap_or("null"));
                    i += 1;
                    continue;
                }
                _ => {}
            }

            if t.kind == Kind::Punct {
                if t.text == "(" {
                    let close = self.matching_paren(i)?;
                    let inner = self.render(i + 1, close)?;
                    out.push('(');
                    out.push_str(&inner);
                    out.push(')');
                    if expect_table
                        && self.is_query(i + 1, close)?
                        && !self.has_table_alias(close + 1, end)
                    {
                        let n = self.generated_derived_table_alias;
                        self.generated_derived_table_alias += 1;
                        out.push_str(" AS ");
                        out.push_str(&quote_ident(&format!("_floci_derived_{n}")));
                    }
                    i = close + 1;
                    expect_table = false;
                    continue;
                }
                if t.text == "*" {
                    let next = self.next_significant(i + 1, end);
                    let mixed_sources = if next >= 0
                        && (self.t7(next).is_keyword("EXCEPT")
                            || self.t7(next).is_keyword("REPLACE"))
                    {
                        None
                    } else {
                        self.mixed_source_projection_star(i)?
                    };
                    if let Some(mixed_sources) = mixed_sources {
                        out.push_str(&mixed_sources);
                        i += 1;
                        continue;
                    }
                    out.push('*');
                    if next >= 0
                        && self.t7(next).is_keyword("EXCEPT")
                        && self.next_significant_is(next + 1, end, "(")
                    {
                        let open = self.next_significant(next + 1, end);
                        let close = self.matching_paren(open)?;
                        let after = self.next_significant(close + 1, end);
                        if after >= 0 && self.t7(after).is_keyword("REPLACE") {
                            out.push_str(&self.star_exclusion_list_3(i, open, close)?);
                        } else {
                            out.push_str(" NOT SIMILAR TO ");
                            out.push_str(&quote_literal(
                                &self.star_exclusion_pattern(i, open, close)?,
                            ));
                        }
                        i = close + 1;
                        continue;
                    }
                    if self.is_projection_star(i)?
                        && next >= 0
                        && self.t7(next).is_keyword("REPLACE")
                    {
                        let hidden = self.present_star_hidden_columns(i)?;
                        if !hidden.is_empty() {
                            out.push_str(" EXCLUDE (");
                            out.push_str(
                                &hidden
                                    .iter()
                                    .map(|h| quote_ident(h))
                                    .collect::<Vec<_>>()
                                    .join(", "),
                            );
                            out.push(')');
                        }
                    }
                    if self.is_projection_star(i)?
                        && (next < 0 || !self.t7(next).is_keyword("REPLACE"))
                        && let Some(exclusion) = self.projection_star_exclusion(i)? {
                            out.push_str(&exclusion);
                        }
                    i += 1;
                    continue;
                }
                if t.text == "," && in_from {
                    expect_table = true;
                    if self.explicit_join_follows(i + 1, end)? {
                        out.push_str(" CROSS JOIN");
                        i += 1;
                        continue;
                    }
                }
                out.push_str(&t.text);
                i += 1;
                continue;
            }

            if t.kind == Kind::Number {
                if self.float_literals.contains_key(&t) {
                    out.push_str(&format!("CAST({} AS DOUBLE)", t.text));
                } else {
                    out.push_str(&t.text);
                }
                i += 1;
                continue;
            }

            let upper = if t.kind == Kind::Ident {
                t.upper()
            } else {
                String::new()
            };

            if expect_table
                && (t.kind == Kind::Ident || t.kind == Kind::Qident)
                && upper != "UNNEST"
                && upper != "LATERAL"
            {
                i = self.render_table_path(i, end, &mut out, &mut range_variables)?;
                expect_table = false;
                continue;
            }
            if expect_table && upper == "UNNEST" {
                i = self.render_unnest(i, end, &mut out)?;
                expect_table = false;
                continue;
            }

            if let Some(parameter_reference) = self.scalar_udf_parameter_alias(&t, i, start, end)? {
                out.push_str(&parameter_reference);
                i += 1;
                continue;
            }

            if let Some(record) = self.unnest_range_value(i)? {
                out.push_str(&record);
                i += 1;
                continue;
            }

            if t.kind == Kind::Qident {
                out.push_str(&quote_path(t.val()));
                i += 1;
                continue;
            }

            if upper == "FROM" && !self.is_distinct_from_operator(i) {
                in_from = true;
                expect_table = true;
            } else if upper == "JOIN" {
                let joined = self.next_significant(i + 1, end);
                let modifier = self.previous_significant(i - 1);
                let bare_join = modifier < 0 || {
                    let m = self.t7(modifier);
                    !(m.is_keyword("LEFT")
                        || m.is_keyword("RIGHT")
                        || m.is_keyword("FULL")
                        || m.is_keyword("INNER")
                        || m.is_keyword("CROSS"))
                };
                if bare_join
                    && joined >= 0
                    && self.t7(joined).is_keyword("UNNEST")
                    && !self.unnest_has_join_condition(joined, end)?
                {
                    out.push_str("CROSS JOIN");
                    expect_table = true;
                    i += 1;
                    continue;
                }
                expect_table = true;
            } else if upper == "ON" {
                expect_table = false;
            } else if upper == "USING" {
                let after = self.next_significant(i + 1, end);
                expect_table = after >= 0 && !self.t7(after).is_punct("(");
            } else if CLAUSE_END_KEYWORDS.contains(upper.as_str()) {
                in_from = false;
                expect_table = false;
                if upper == "UNION" || upper == "INTERSECT" || upper == "EXCEPT" {
                    out.push_str(&t.text);
                    let next = self.next_significant(i + 1, end);
                    if next >= 0 && self.t7(next).is_keyword("DISTINCT") {
                        i = next + 1;
                    } else {
                        i += 1;
                    }
                    continue;
                }
            }

            let next = self.next_significant(i + 1, end);
            if upper == "SAFE" && next >= 0 && self.t7(next).is_punct(".") {
                let function = self.next_significant(next + 1, end);
                let open = if function < 0 {
                    -1
                } else {
                    self.next_significant(function + 1, end)
                };
                if function >= 0 && open >= 0 && self.t7(open).is_punct("(") {
                    let close = self.matching_paren(open)?;
                    let name = self.t7(function).upper();
                    if let Some(call) = self.render_safe_call(&name, open, close)? {
                        out.push_str(&call);
                        i = close + 1;
                        continue;
                    }
                }
            }
            if upper == "NET" && next >= 0 && self.t7(next).is_punct(".") {
                let function = self.next_significant(next + 1, end);
                let open = if function < 0 {
                    -1
                } else {
                    self.next_significant(function + 1, end)
                };
                if function >= 0 && open >= 0 && self.t7(open).is_punct("(") {
                    let close = self.matching_paren(open)?;
                    let name = self.t7(function).upper();
                    if let Some(call) = self.render_net(&name, open, close)? {
                        out.push_str(&call);
                        i = close + 1;
                        continue;
                    }
                }
            }
            if upper == "HLL_COUNT" && !self.is_preceded_by_dot(i) {
                let dot = next;
                let function = if dot < 0 {
                    -1
                } else {
                    self.next_significant(dot + 1, end)
                };
                let open = if function < 0 {
                    -1
                } else {
                    self.next_significant(function + 1, end)
                };
                if dot >= 0
                    && self.t7(dot).is_punct(".")
                    && function >= 0
                    && self.t7(function).kind == Kind::Ident
                    && open >= 0
                    && self.t7(open).is_punct("(")
                {
                    let close = self.matching_paren(open)?;
                    let name = self.t7(function).upper();
                    if let Some(call) = self.render_hll_count(&name, open, close)? {
                        out.push_str(&call);
                        i = close + 1;
                        continue;
                    }
                }
            }
            if upper == "IN" && next >= 0 && self.t7(next).is_keyword("UNNEST") {
                let open = self.next_significant(next + 1, end);
                if open >= 0 && self.t7(open).is_punct("(") {
                    let close = self.matching_paren(open)?;
                    let inner = self.render(open + 1, close)?;
                    out.push_str(&t.text);
                    out.push_str(" (SELECT UNNEST(");
                    out.push_str(&inner);
                    out.push_str("))");
                    i = close + 1;
                    continue;
                }
            }
            if next >= 0 && self.t7(next).kind == Kind::String && is_typed_literal(&upper) {
                out.push_str(&typed_literal(&upper, self.t7(next).val()));
                i = next + 1;
                continue;
            }
            if next >= 0
                && self.t7(next).is_punct("(")
                && SHIMMED_FUNCTIONS.contains(upper.as_str())
                && !self.is_preceded_by_dot(i)
            {
                let close = self.matching_paren(next)?;
                if let Some(call) = self.render_call(&upper, &t.text, next, close)? {
                    out.push_str(&call);
                    i = close + 1;
                    continue;
                }
            }
            if upper == "CURRENT_TIMESTAMP" || upper == "CURRENT_DATE" {
                out.push_str(&t.text.to_lowercase());
                i += 1;
                continue;
            }
            let call = next >= 0 && self.t7(next).is_punct("(");
            if !call
                && DUCKDB_ONLY_RESERVED.contains(t.text.to_lowercase().as_str())
                && !self.is_frame_bound_row(i)
            {
                out.push_str(&quote_ident(&t.text));
            } else {
                out.push_str(&t.text);
            }
            i += 1;
        }
        Ok(out)
    }

    pub(crate) fn is_frame_bound_row(&mut self, index: i32) -> bool {
        if !self.t7(index).is_keyword("ROW") {
            return false;
        }
        let mut k = index - 1;
        while k >= 0 && self.t7(k).kind == Kind::Space {
            k -= 1;
        }
        k >= 0 && self.t7(k).is_keyword("CURRENT")
    }

    pub(crate) fn scalar_udf_parameter_alias(
        &mut self,
        token: &Tok,
        index: i32,
        start: i32,
        end: i32,
    ) -> Res<Option<String>> {
        if self.scalar_udf_parameter_aliases.is_empty()
            || token.kind != Kind::Ident && token.kind != Kind::Qident
        {
            return Ok(None);
        }
        let name = token.identifier_text().to_lowercase();
        let Some(alias) = self.scalar_udf_parameter_aliases.get(&name).cloned() else {
            return Ok(None);
        };
        if self
            .scalar_udf_subquery_aliases(start, end, index)?
            .contains(&name)
        {
            return Ok(None);
        }
        let previous = self.previous_significant(index - 1);
        let next = self.next_significant(index + 1, end);
        if previous >= 0 && (self.t7(previous).is_punct(".") || self.t7(previous).is_keyword("AS"))
        {
            return Ok(None);
        }
        if (next >= 0 && self.t7(next).is_punct("("))
            || self.is_date_part_syntax(index, end)
            || self.is_interval_part_syntax(index)
        {
            return Ok(None);
        }
        Ok(Some(alias))
    }

    pub(crate) fn scalar_udf_subquery_aliases(
        &mut self,
        start: i32,
        end: i32,
        index: i32,
    ) -> Res<IndexSet<String>> {
        if !self.scalar_udf_body || !self.is_query(start, end)? {
            return Ok(IndexSet::new());
        }
        let mut segment_start = start;
        let mut segment_end = end;
        let mut depth = 0;
        for i in start..end {
            let token = self.t7(i);
            if token.is_punct("(") {
                depth += 1;
            } else if token.is_punct(")") {
                depth -= 1;
            } else if depth == 0
                && (token.is_keyword("UNION")
                    || token.is_keyword("INTERSECT")
                    || token.is_keyword("EXCEPT"))
            {
                if i < index {
                    segment_start = i + 1;
                } else {
                    segment_end = i;
                    break;
                }
            }
        }

        let mut aliases: IndexSet<String> = IndexSet::new();
        let mut in_from = false;
        depth = 0;
        for i in segment_start..segment_end {
            let token = self.t7(i);
            if token.is_punct("(") {
                depth += 1;
                continue;
            }
            if token.is_punct(")") {
                depth -= 1;
                continue;
            }
            if depth != 0 || token.kind == Kind::Space {
                continue;
            }
            if token.is_keyword("FROM") {
                in_from = true;
                continue;
            }
            if in_from
                && token.kind == Kind::Ident
                && CLAUSE_END_KEYWORDS.contains(token.upper().as_str())
            {
                in_from = false;
                continue;
            }
            if in_from && token.is_keyword("AS") {
                let alias = self.next_significant(i + 1, segment_end);
                if alias >= 0 && is_named(&self.t7(alias)) {
                    aliases.insert(self.t7(alias).identifier_text().to_lowercase());
                }
                continue;
            }
            if in_from
                && is_named(&token)
                && (token.kind == Kind::Qident
                    || !NON_ALIAS_KEYWORDS.contains(token.upper().as_str()))
            {
                let previous = self.previous_significant(i - 1);
                let mut follows_parenthesized_source = false;
                if previous >= segment_start && self.t7(previous).is_punct(")") {
                    let open = self.matching_open(previous, "(", ")")?;
                    let callee = self.previous_significant(open - 1);
                    follows_parenthesized_source = open >= segment_start
                        && (self.is_query(open + 1, previous)?
                            || callee >= segment_start && self.t7(callee).is_keyword("UNNEST"));
                }
                let follows_table_name =
                    self.scalar_udf_table_source_ends_at(previous, segment_start);
                if follows_parenthesized_source || follows_table_name {
                    aliases.insert(token.identifier_text().to_lowercase());
                }
            }
        }
        Ok(aliases)
    }

    pub(crate) fn scalar_udf_table_source_ends_at(&mut self, last: i32, start: i32) -> bool {
        if last < start || !is_named(&self.t7(last)) {
            return false;
        }
        let mut first = last;
        loop {
            let dot = self.previous_significant(first - 1);
            let segment = self.previous_significant(dot - 1);
            if dot < start
                || segment < start
                || !self.t7(dot).is_punct(".")
                || !is_named(&self.t7(segment))
            {
                break;
            }
            first = segment;
        }
        let introducer = self.previous_significant(first - 1);
        introducer >= start
            && (self.t7(introducer).is_keyword("FROM")
                || self.t7(introducer).is_keyword("JOIN")
                || self.t7(introducer).is_punct(","))
    }

    pub(crate) fn is_interval_part_syntax(&mut self, index: i32) -> bool {
        let mut interval_before = false;
        let mut i = 0;
        while i < index && i < self.tokens.len() as i32 {
            if self.t7(i).is_keyword("INTERVAL") {
                interval_before = true;
                break;
            }
            i += 1;
        }
        if !interval_before {
            return false;
        }
        let significant = self.significant_indexes();
        let mut significant_tokens: Vec<Tok> = Vec::with_capacity(significant.len());
        let mut token_position = -1;
        for (i, &s) in significant.iter().enumerate() {
            significant_tokens.push(self.t7(s));
            if s == index {
                token_position = i as i32;
            }
        }
        if token_position < 0 {
            return false;
        }
        for i in 0..token_position {
            if significant_tokens[i as usize].is_keyword("INTERVAL")
                && interval_end(&significant_tokens, i) == token_position
            {
                return true;
            }
        }
        false
    }

    pub(crate) fn is_date_part_syntax(&mut self, index: i32, end: i32) -> bool {
        let next = self.next_significant(index + 1, end);
        let mut depth = 0;
        let mut i = index - 1;
        while i >= 0 {
            let token = self.t7(i);
            if token.is_punct(")") || token.is_punct("]") {
                depth += 1;
            } else if token.is_punct("(") || token.is_punct("[") {
                if depth > 0 {
                    depth -= 1;
                    i -= 1;
                    continue;
                }
                if token.is_punct("[") {
                    return false;
                }
                let callee = self.previous_significant(i - 1);
                if callee < 0 || self.t7(callee).kind != Kind::Ident {
                    return false;
                }
                let function = self.t7(callee).upper();
                if function == "EXTRACT" {
                    return next >= 0 && self.t7(next).is_keyword("FROM");
                }
                if function == "WEEK" {
                    return true;
                }
                let part_argument = DATE_PART_ARGUMENT.get(function.as_str()).copied();
                return part_argument.is_some_and(|p| self.function_argument_index(i, index) == p);
            }
            i -= 1;
        }
        false
    }

    pub(crate) fn function_argument_index(&mut self, open: i32, index: i32) -> i32 {
        let mut argument = 0;
        let mut parens = 0;
        let mut brackets = 0;
        let mut angles = 0;
        for i in (open + 1)..index {
            let token = self.t7(i);
            if token.is_punct("(") {
                parens += 1;
            } else if token.is_punct(")") {
                parens -= 1;
            } else if token.is_punct("[") {
                brackets += 1;
            } else if token.is_punct("]") {
                brackets -= 1;
            } else if token.is_punct("<") && self.opens_type_arguments(i, angles) {
                angles += 1;
            } else if angles > 0 && token.is_punct(">") {
                angles -= 1;
            } else if angles > 0 && token.is_punct(">>") {
                angles = 0.max(angles - 2);
            } else if token.is_punct(",") && parens == 0 && brackets == 0 && angles == 0 {
                argument += 1;
            }
        }
        argument
    }

    pub(crate) fn unnest_has_join_condition(&mut self, unnest: i32, end: i32) -> Res<bool> {
        let open = self.next_significant(unnest + 1, end);
        if open < 0 || !self.t7(open).is_punct("(") {
            return Ok(false);
        }
        let close = self.matching_paren(open)?;
        let mut depth = 0;
        for i in (close + 1)..end {
            let token = self.t7(i);
            if token.is_punct("(") {
                depth += 1;
            } else if token.is_punct(")") {
                if depth == 0 {
                    return Ok(false);
                }
                depth -= 1;
            } else if depth == 0 && (token.is_keyword("ON") || token.is_keyword("USING")) {
                return Ok(true);
            } else if depth == 0
                && (token.is_punct(",")
                    || [
                        "JOIN",
                        "WHERE",
                        "GROUP",
                        "HAVING",
                        "QUALIFY",
                        "WINDOW",
                        "ORDER",
                        "LIMIT",
                        "UNION",
                        "INTERSECT",
                        "EXCEPT",
                    ]
                    .iter()
                    .any(|k| token.is_keyword(k)))
            {
                return Ok(false);
            }
        }
        Ok(false)
    }

    pub(crate) fn star_exclusion_pattern(
        &mut self,
        star: i32,
        open: i32,
        close: i32,
    ) -> Res<String> {
        let mut names = self.projection_star_hidden_columns(star)?;
        for token in self.significant_2(open + 1, close) {
            if is_named(&token) {
                names.push(token.identifier_text().to_string());
            }
        }
        Ok(format!(
            "(?i)^({})$",
            names
                .iter()
                .map(|n| regex_literal(n))
                .collect::<Vec<_>>()
                .join("|")
        ))
    }

    pub(crate) fn star_exclusion_list_3(
        &mut self,
        star: i32,
        open: i32,
        close: i32,
    ) -> Res<String> {
        self.star_exclusion_list_4(star, open, close, None)
    }

    pub(crate) fn star_exclusion_list_4(
        &mut self,
        star: i32,
        open: i32,
        close: i32,
        correlated_source: Option<&ProjectionSource>,
    ) -> Res<String> {
        let source = match correlated_source {
            Some(s) => Some(s.clone()),
            None => self.projection_source_for_star(star)?,
        };
        let mut names: Vec<String> = Vec::new();
        for hidden in self.present_star_hidden_columns(star)? {
            add_hidden_exclusion(&mut names, &hidden, source.as_ref());
        }
        if let Some(correlated) = correlated_source {
            for hidden in self.present_source_hidden_columns(correlated)? {
                add_hidden_exclusion(&mut names, &hidden, source.as_ref());
            }
        }
        for token in self.significant_2(open + 1, close) {
            if is_named(&token) {
                names.push(token.identifier_text().to_string());
            }
        }
        Ok(format!(
            " EXCLUDE ({})",
            distinct(names)
                .iter()
                .map(|n| quote_ident(n))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
}

pub(crate) fn add_hidden_exclusion(
    names: &mut Vec<String>,
    hidden: &str,
    source: Option<&ProjectionSource>,
) {
    if hidden != "_TABLE_SUFFIX" || source.is_some_and(|s| s.wildcard_table) {
        names.push(hidden.to_string());
    }
}

impl<'a> Translator<'a> {
    pub(crate) fn present_star_hidden_columns(&mut self, star: i32) -> Res<Vec<String>> {
        let mut names = self.offset_star_hidden_columns(star)?;
        for source in self.projection_sources_for_star(star)? {
            names.extend(self.present_source_hidden_columns(&source)?);
        }
        Ok(distinct(names))
    }

    pub(crate) fn present_source_hidden_columns(
        &mut self,
        source: &ProjectionSource,
    ) -> Res<Vec<String>> {
        if !source.direct_table {
            return Ok(vec![]);
        }
        let mut names: Vec<String> = Vec::new();
        let r = self.projection_source_table(source.start_token)?;
        let columns = match r {
            None => None,
            Some(r) => (self.columns_of)(&r),
        };
        if let Some(columns) = columns {
            for hidden in [
                PARTITION_DATE,
                PARTITION_TIME,
                DML_ORIGINAL_PARTITION_TIME,
                DML_ORIGINAL_UNPARTITIONED,
            ] {
                if columns.contains(&hidden.to_lowercase()) {
                    names.push(hidden.to_string());
                }
            }
        }
        if source.wildcard_table && !names.iter().any(|n| n == "_TABLE_SUFFIX") {
            names.push("_TABLE_SUFFIX".to_string());
        }
        Ok(names)
    }

    pub(crate) fn mixed_source_projection_star(&mut self, star: i32) -> Res<Option<String>> {
        if !self.is_projection_star(star)? || self.is_preceded_by_dot(star) {
            return Ok(None);
        }
        let sources = self.projection_sources_for_star(star)?;
        if sources.len() < 2
            || !sources.iter().any(|s| s.direct_table)
            || sources.iter().all(|s| s.direct_table)
            || sources.iter().any(|s| s.alias.is_none())
        {
            return Ok(None);
        }
        for source in sources.iter().filter(|s| s.direct_table) {
            if self.projection_source_columns(source)?.is_none() {
                return Ok(None);
            }
        }
        let mut any_hidden = false;
        for source in sources.iter().filter(|s| s.direct_table) {
            if !self.present_source_hidden_columns(source)?.is_empty() {
                any_hidden = true;
                break;
            }
        }
        if !any_hidden {
            return Ok(None);
        }
        let mut projections: Vec<String> = Vec::new();
        let using_projections = self.using_projections_for_star(star, &sources)?;
        for using in &using_projections {
            let merged = format!(
                "COALESCE({})",
                using
                    .sources
                    .iter()
                    .map(|s| format!(
                        "{}.{}",
                        quote_ident(s.alias.as_deref().expect("non-null alias")),
                        quote_ident(&using.name)
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            projections.push(format!("{merged} AS {}", quote_ident(&using.name)));
        }
        for source in &sources {
            let mut projection = format!(
                "{}.*",
                quote_ident(source.alias.as_deref().expect("non-null alias"))
            );
            let mut hidden: Vec<String> = using_projections
                .iter()
                .filter(|u| u.sources.contains(source))
                .map(|u| u.name.clone())
                .collect();
            hidden.extend(self.present_source_hidden_columns(source)?);
            if let Some(column) = &source.offset_value_column {
                hidden.push(column.clone());
            }
            if !self.source_has_visible_column(source, &hidden)? {
                continue;
            }
            if !hidden.is_empty() {
                projection.push_str(" NOT SIMILAR TO ");
                projection.push_str(&quote_literal(&format!(
                    "(?i)^({})$",
                    hidden
                        .iter()
                        .map(|h| regex_literal(h))
                        .collect::<Vec<_>>()
                        .join("|")
                )));
            }
            projections.push(projection);
        }
        Ok(Some(projections.join(", ")))
    }

    pub(crate) fn source_has_visible_column(
        &mut self,
        source: &ProjectionSource,
        hidden: &[String],
    ) -> Res<bool> {
        let Some(columns) = self.projection_source_columns(source)? else {
            return Ok(true);
        };
        let hidden_names: IndexSet<String> = hidden.iter().map(|n| n.to_lowercase()).collect();
        Ok(columns.iter().any(|c| !hidden_names.contains(c)))
    }

    pub(crate) fn projection_source_columns(
        &mut self,
        source: &ProjectionSource,
    ) -> Res<Option<IndexSet<String>>> {
        let start = source.start_token;
        if self.t7(start).is_punct("(") {
            return self.parenthesized_query_columns(start);
        }
        if source.direct_table {
            let r = self.projection_source_table(start)?;
            return Ok(match r {
                None => None,
                Some(r) => (self.columns_of)(&r),
            });
        }
        Ok(None)
    }

    pub(crate) fn parenthesized_query_columns(
        &mut self,
        open: i32,
    ) -> Res<Option<IndexSet<String>>> {
        let close = self.matching_paren(open)?;
        let depth = self.parenthesis_depth(open)? + 1;
        for i in (open + 1)..close {
            if !self.t7(i).is_keyword("SELECT") || self.parenthesis_depth(i)? != depth {
                continue;
            }
            let Some(items) = self.select_items(i) else {
                return Ok(None);
            };
            let mut columns: IndexSet<String> = IndexSet::new();
            for item in &items {
                let expression = self.significant_2(item[0], item[1]);
                if expression.is_empty() || is_star_projection(&expression) {
                    return Ok(None);
                }
                let name = expression.last().expect("NoSuchElementException");
                if !is_named(name) {
                    return Ok(None);
                }
                columns.insert(name.identifier_text().to_lowercase());
            }
            return Ok(Some(columns));
        }
        Ok(None)
    }

    pub(crate) fn using_projections_for_star(
        &mut self,
        star: i32,
        sources: &[ProjectionSource],
    ) -> Res<Vec<UsingProjection>> {
        let depth = self.parenthesis_depth(star)?;
        let mut merged: IndexMap<String, UsingProjection> = IndexMap::new();
        let mut output_order: Vec<String> = Vec::new();
        for source_index in 1..sources.len() {
            let joined = sources[source_index].clone();
            let mut joined_columns: Vec<String> = Vec::new();
            for column in self.using_columns_after_source(&joined, depth)? {
                let key = column.to_lowercase();
                let existing = merged.get(&key).cloned();
                let mut participants = match &existing {
                    None => {
                        let mut p = Vec::new();
                        for source in &sources[..source_index] {
                            if self.source_exposes_column(source, &column)? {
                                p.push(source.clone());
                            }
                        }
                        p
                    }
                    Some(e) => e.sources.clone(),
                };
                participants.push(joined.clone());
                let name = match existing {
                    None => column,
                    Some(e) => e.name,
                };
                merged.insert(
                    key.clone(),
                    UsingProjection {
                        name,
                        sources: participants,
                    },
                );
                joined_columns.push(key);
            }
            output_order.retain(|k| !joined_columns.contains(k));
            output_order.splice(0..0, joined_columns);
        }
        Ok(output_order
            .iter()
            .map(|k| merged.get(k).cloned().expect("merged using column"))
            .collect())
    }

    pub(crate) fn using_columns_after_source(
        &mut self,
        source: &ProjectionSource,
        depth: i32,
    ) -> Res<Vec<String>> {
        let mut i = source.start_token + 1;
        while i < self.tokens.len() as i32 {
            let current_depth = self.parenthesis_depth(i)?;
            let token = self.t7(i);
            if current_depth < depth
                || current_depth == depth
                    && (token.is_keyword("JOIN")
                        || token.is_punct(",")
                        || token.kind == Kind::Ident
                            && CLAUSE_END_KEYWORDS.contains(token.upper().as_str()))
            {
                break;
            }
            if current_depth != depth || !token.is_keyword("USING") {
                i += 1;
                continue;
            }
            let open = self.next_significant(i + 1, self.tokens.len() as i32);
            if open < 0 || !self.t7(open).is_punct("(") {
                return Ok(vec![]);
            }
            let close = self.matching_paren(open)?;
            return Ok(self
                .significant_2(open + 1, close)
                .iter()
                .filter(|c| is_named(c))
                .map(|c| c.identifier_text().to_string())
                .collect());
        }
        Ok(vec![])
    }

    pub(crate) fn projection_star_exclusion(&mut self, star: i32) -> Res<Option<String>> {
        let names = self.projection_star_hidden_columns(star)?;
        if names.is_empty() {
            return Ok(None);
        }
        Ok(Some(format!(
            " NOT SIMILAR TO {}",
            quote_literal(&format!(
                "^({})$",
                names
                    .iter()
                    .map(|n| regex_literal(n))
                    .collect::<Vec<_>>()
                    .join("|")
            ))
        )))
    }

    pub(crate) fn projection_star_hidden_columns(&mut self, star: i32) -> Res<Vec<String>> {
        let sources = self.projection_sources_for_star(star)?;
        let mut names: Vec<String> = Vec::new();
        let all_direct = !sources.is_empty() && sources.iter().all(|s| s.direct_table);
        for (i, source) in sources.iter().enumerate() {
            if !source.direct_table {
                continue;
            }
            if self.projection_source_columns(source)?.is_none() {
                if all_direct || i == 0 {
                    names.push(PARTITION_DATE.to_string());
                    names.push(PARTITION_TIME.to_string());
                    if self.source_exposes_column(source, DML_ORIGINAL_PARTITION_TIME)? {
                        names.push(DML_ORIGINAL_PARTITION_TIME.to_string());
                    }
                    if self.source_exposes_column(source, DML_ORIGINAL_UNPARTITIONED)? {
                        names.push(DML_ORIGINAL_UNPARTITIONED.to_string());
                    }
                    names.push("_TABLE_SUFFIX".to_string());
                }
            } else {
                names.extend(self.present_source_hidden_columns(source)?);
            }
        }
        names.extend(self.offset_star_hidden_columns(star)?);
        Ok(distinct(names))
    }

    pub(crate) fn offset_star_hidden_columns(&mut self, star: i32) -> Res<Vec<String>> {
        let previous = self.previous_significant(star - 1);
        if previous >= 0 && self.t7(previous).is_punct(".") {
            return Ok(vec![]);
        }
        Ok(self
            .projection_sources_for_star(star)?
            .into_iter()
            .filter_map(|s| s.offset_value_column)
            .collect())
    }

    pub(crate) fn projection_source_for_star(
        &mut self,
        star: i32,
    ) -> Res<Option<ProjectionSource>> {
        let sources = self.projection_sources_for_star(star)?;
        Ok(sources.into_iter().next())
    }

    pub(crate) fn projection_sources_for_star(&mut self, star: i32) -> Res<Vec<ProjectionSource>> {
        let depth = self.parenthesis_depth(star)?;
        let mut from = -1;
        for i in (star + 1)..self.tokens.len() as i32 {
            let current_depth = self.parenthesis_depth(i)?;
            if current_depth < depth {
                break;
            }
            if current_depth == depth && self.is_from_clause(i) {
                from = i;
                break;
            }
            if current_depth == depth
                && self.t7(i).kind == Kind::Ident
                && CLAUSE_END_KEYWORDS.contains(self.t7(i).upper().as_str())
                && !self.follows_star(i)
            {
                break;
            }
        }
        if from < 0 {
            return Ok(vec![]);
        }
        let dot = self.previous_significant(star - 1);
        let mut qualifier: Option<String> = None;
        if dot >= 0 && self.t7(dot).is_punct(".") {
            let name = self.previous_significant(dot - 1);
            if name < 0 || !is_named(&self.t7(name)) {
                return Ok(vec![]);
            }
            qualifier = Some(self.t7(name).identifier_text().to_string());
        }
        let sources = self.projection_sources(from, depth)?;
        Ok(match qualifier {
            None => sources,
            Some(name) => sources
                .into_iter()
                .filter(|s| {
                    s.alias
                        .as_deref()
                        .is_some_and(|a| equals_ignore_case(a, &name))
                })
                .collect(),
        })
    }

    pub(crate) fn unnest_range_value(&mut self, index: i32) -> Res<Option<String>> {
        let token = self.t7(index);
        if token.kind != Kind::Ident && token.kind != Kind::Qident
            || self.is_preceded_by_dot(index)
            || self.is_using_column_list(index)?
            || self.is_date_part_syntax(index, self.tokens.len() as i32)
            || self.is_interval_part_syntax(index)
        {
            return Ok(None);
        }
        let next = self.next_significant(index + 1, self.tokens.len() as i32);
        let previous = self.previous_significant(index - 1);
        if next >= 0 && self.t7(next).is_punct("(")
            || previous >= 0 && self.t7(previous).is_keyword("AS")
        {
            return Ok(None);
        }
        let mut depth = self.parenthesis_depth(index)?;
        let mut nearest_select = -1;
        let mut source: Option<ProjectionSource> = None;
        let mut i = index - 1;
        while i >= 0 {
            depth = depth.min(self.parenthesis_depth(i)?);
            if !self.t7(i).is_keyword("SELECT") || self.parenthesis_depth(i)? != depth {
                i -= 1;
                continue;
            }
            if nearest_select < 0 {
                nearest_select = i;
            }
            let from = self.query_from(i, depth)?;
            let sources = if from < 0 {
                vec![]
            } else {
                self.projection_sources(from, depth)?
            };
            source = sources
                .iter()
                .find(|c| {
                    c.alias
                        .as_deref()
                        .is_some_and(|a| equals_ignore_case(a, token.identifier_text()))
                })
                .cloned();
            if source.is_some() {
                break;
            }
            for candidate in &sources {
                if self.source_exposes_column(candidate, token.identifier_text())? {
                    return Ok(None);
                }
            }
            depth -= 1;
            i -= 1;
        }
        let Some(source) = source else {
            return Ok(None);
        };
        if source.next_token - 1 == index {
            return Ok(None);
        }
        let value = if let Some(column) = &source.offset_value_column {
            quote_ident(column)
        } else if source.struct_alias_collision && !(next >= 0 && self.t7(next).is_punct(".")) {
            format!(
                "struct_pack(*COLUMNS({}.*))",
                quote_ident(source.alias.as_deref().expect("non-null alias"))
            )
        } else {
            return Ok(None);
        };
        if let Some(items) = self.select_items(nearest_select) {
            for item in &items {
                if self.implicit_select_alias(item[0], item[1]) == index {
                    return Ok(None);
                }
                if self.next_significant(item[0], item[1]) == index
                    && self.next_significant(index + 1, item[1]) < 0
                {
                    return Ok(Some(format!(
                        "{value} AS {}",
                        quote_ident(token.identifier_text())
                    )));
                }
            }
        }
        Ok(Some(value))
    }

    pub(crate) fn is_using_column_list(&mut self, index: i32) -> Res<bool> {
        let mut depth = 0;
        let mut i = index - 1;
        while i >= 0 {
            if self.t7(i).is_punct(")") {
                depth += 1;
            } else if self.t7(i).is_punct("(") {
                if depth == 0 {
                    let previous = self.previous_significant(i - 1);
                    if !(previous >= 0 && self.t7(previous).is_keyword("USING")) {
                        return Ok(false);
                    }
                    let close = self.matching_paren(i)?;
                    return Ok(!self.is_query(i + 1, close)?);
                }
                depth -= 1;
            }
            i -= 1;
        }
        Ok(false)
    }

    pub(crate) fn query_from(&mut self, select: i32, depth: i32) -> Res<i32> {
        for i in (select + 1)..self.tokens.len() as i32 {
            let current_depth = self.parenthesis_depth(i)?;
            if current_depth < depth
                || current_depth == depth
                    && self.t7(i).kind == Kind::Ident
                    && CLAUSE_END_KEYWORDS.contains(self.t7(i).upper().as_str())
            {
                break;
            }
            if current_depth == depth && self.is_from_clause(i) {
                return Ok(i);
            }
        }
        Ok(-1)
    }

    pub(crate) fn parenthesized_query_exposes_column(
        &mut self,
        open: i32,
        name: &str,
    ) -> Res<bool> {
        let close = self.matching_paren(open)?;
        let depth = self.parenthesis_depth(open)? + 1;
        for i in (open + 1)..close {
            if self.t7(i).is_keyword("SELECT") && self.parenthesis_depth(i)? == depth {
                let Some(items) = self.select_items(i) else {
                    return Ok(false);
                };
                for item in &items {
                    let expression = self.significant_2(item[0], item[1]);
                    if !expression.is_empty()
                        && is_star_projection(&expression)
                        && self.star_projection_exposes_column(item[0], item[1], name)?
                    {
                        return Ok(true);
                    }
                    if !expression.is_empty()
                        && !is_star_projection(&expression)
                        && is_named(expression.last().expect("non-empty"))
                        && equals_ignore_case(
                            expression.last().expect("non-empty").identifier_text(),
                            name,
                        )
                    {
                        return Ok(true);
                    }
                }
                return Ok(false);
            }
        }
        Ok(false)
    }

    pub(crate) fn star_projection_exposes_column(
        &mut self,
        start: i32,
        end: i32,
        name: &str,
    ) -> Res<bool> {
        let mut star = -1;
        for i in start..end {
            if self.t7(i).is_punct("*") {
                star = i;
                break;
            }
        }
        if star < 0 {
            return Ok(false);
        }
        let modifier = self.next_significant(star + 1, end);
        if modifier >= 0 && self.t7(modifier).is_keyword("EXCEPT") {
            let open = self.next_significant(modifier + 1, end);
            if open >= 0 && self.t7(open).is_punct("(") {
                let close = self.matching_paren(open)?;
                let excluded = self
                    .significant_2(open + 1, close)
                    .iter()
                    .filter(|t| is_named(t))
                    .any(|t| equals_ignore_case(t.identifier_text(), name));
                if excluded {
                    return Ok(false);
                }
            }
        }
        for source in self.projection_sources_for_star(star)? {
            if self.source_exposes_column(&source, name)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn cte_body_open(&mut self, name: &str, before: i32) -> i32 {
        let mut i = before - 1;
        while i >= 0 {
            let token = self.t7(i);
            if !is_named(&token) || !equals_ignore_case(token.identifier_text(), name) {
                i -= 1;
                continue;
            }
            let previous = self.previous_significant(i - 1);
            let as_ = self.next_significant(i + 1, self.tokens.len() as i32);
            let open = if as_ < 0 {
                -1
            } else {
                self.next_significant(as_ + 1, self.tokens.len() as i32)
            };
            if previous >= 0
                && (self.t7(previous).is_keyword("WITH")
                    || self.t7(previous).is_keyword("RECURSIVE")
                    || self.t7(previous).is_punct(","))
                && as_ >= 0
                && self.t7(as_).is_keyword("AS")
                && open >= 0
                && self.t7(open).is_punct("(")
            {
                return open;
            }
            i -= 1;
        }
        -1
    }

    pub(crate) fn source_exposes_column(
        &mut self,
        source: &ProjectionSource,
        name: &str,
    ) -> Res<bool> {
        let start = source.start_token;
        let first = self.t7(start);
        if first.is_punct("(") {
            return self.parenthesized_query_exposes_column(start, name);
        } else if source.direct_table {
            let r = self.projection_source_table(start)?;
            let columns = match r {
                None => None,
                Some(r) => (self.columns_of)(&r),
            };
            return Ok(columns.is_some_and(|c| c.contains(&name.to_lowercase())));
        } else if !source.direct_table && is_named(&first) && !first.is_keyword("UNNEST") {
            let body = self.cte_body_open(first.identifier_text(), start);
            return Ok(body >= 0 && self.parenthesized_query_exposes_column(body, name)?);
        } else if first.is_keyword("UNNEST") {
            let open = self.next_significant(start + 1, self.tokens.len() as i32);
            let close = self.matching_paren(open)?;
            if self.is_explicit_struct_array(open, close) {
                let bracket = self.next_significant(open + 1, close);
                let struct_ = self.next_significant(bracket + 1, close);
                let struct_open = self.next_significant(struct_ + 1, close);
                if struct_open >= 0 && self.t7(struct_open).is_punct("(") {
                    let struct_close = self.matching_paren(struct_open)?;
                    return Ok(self
                        .google_sql_struct_fields(struct_open, struct_close)?
                        .contains_key(&name.to_lowercase()));
                }
            }
        }
        Ok(false)
    }

    pub(crate) fn projection_source_table(&mut self, start: i32) -> Res<Option<TableRef>> {
        let mut segments: Vec<String> = Vec::new();
        let mut current = start;
        while current < self.tokens.len() as i32 {
            let name = self.t7(current);
            if name.kind == Kind::Qident {
                segments.extend(name.val().split('.').map(str::to_string));
            } else if name.kind == Kind::Ident {
                segments.push(name.identifier_text().to_string());
            } else {
                break;
            }
            let dot = self.next_significant(current + 1, self.tokens.len() as i32);
            let after_dot = if dot < 0 {
                -1
            } else {
                self.next_significant(dot + 1, self.tokens.len() as i32)
            };
            if dot < 0
                || !self.t7(dot).is_punct(".")
                || after_dot < 0
                || !is_named(&self.t7(after_dot))
            {
                break;
            }
            current = after_dot;
        }
        self.table_ref_or_null(&segments)
    }

    pub(crate) fn projection_sources(
        &mut self,
        from: i32,
        depth: i32,
    ) -> Res<Vec<ProjectionSource>> {
        let mut sources: Vec<ProjectionSource> = Vec::new();
        let mut expect_source = true;
        let mut i = from + 1;
        while i < self.tokens.len() as i32 {
            let current_depth = self.parenthesis_depth(i)?;
            if current_depth < depth {
                break;
            }
            let token = self.t7(i);
            if current_depth == depth
                && token.kind == Kind::Ident
                && CLAUSE_END_KEYWORDS.contains(token.upper().as_str())
            {
                break;
            }
            if current_depth == depth && (token.is_keyword("JOIN") || token.is_punct(",")) {
                expect_source = true;
                i += 1;
                continue;
            }
            if !expect_source || current_depth != depth || token.kind == Kind::Space {
                i += 1;
                continue;
            }
            if token.is_keyword("LATERAL") {
                i += 1;
                continue;
            }
            let Some(source) = self.parse_projection_source(i)? else {
                expect_source = false;
                i += 1;
                continue;
            };
            expect_source = false;
            i = source.next_token - 1;
            sources.push(source);
            i += 1;
        }
        Ok(sources)
    }

    pub(crate) fn parse_projection_source(&mut self, source: i32) -> Res<Option<ProjectionSource>> {
        let first = self.t7(source);
        if first.is_punct("(") {
            let close = self.matching_paren(source)?;
            let alias = self.source_alias(close + 1, None);
            return Ok(Some(ProjectionSource {
                alias: alias.name,
                direct_table: false,
                wildcard_table: false,
                struct_alias_collision: false,
                next_token: alias.next_token,
                offset_value_column: None,
                start_token: source,
            }));
        }
        if first.is_keyword("UNNEST") {
            let open = self.next_significant(source + 1, self.tokens.len() as i32);
            if open < 0 || !self.t7(open).is_punct("(") {
                return Ok(None);
            }
            let close = self.matching_paren(open)?;
            let alias = self.source_alias(close + 1, None);
            let after_alias = self.next_significant(alias.next_token, self.tokens.len() as i32);
            if alias.name.is_some() && after_alias >= 0 && self.t7(after_alias).is_keyword("WITH") {
                let offset = self.unnest_offset(after_alias, self.tokens.len() as i32)?;
                return Ok(Some(ProjectionSource {
                    alias: alias.name,
                    direct_table: false,
                    wildcard_table: false,
                    struct_alias_collision: false,
                    next_token: offset.next_token,
                    offset_value_column: Some(self.offset_value_column(source)),
                    start_token: source,
                }));
            }
            let expanded = alias.name.is_some()
                && self.is_explicit_struct_array(open, close)
                && !(after_alias >= 0 && self.t7(after_alias).is_keyword("WITH"));
            let mut collision = false;
            if expanded {
                let bracket = self.next_significant(open + 1, close);
                let struct_ = self.next_significant(bracket + 1, close);
                let struct_open = self.next_significant(struct_ + 1, close);
                if struct_open >= 0 && self.t7(struct_open).is_punct("(") {
                    let struct_close = self.matching_paren(struct_open)?;
                    collision = self
                        .google_sql_struct_fields(struct_open, struct_close)?
                        .contains_key(
                            &alias
                                .name
                                .as_deref()
                                .expect("non-null alias")
                                .to_lowercase(),
                        );
                }
            }
            let value_column = if expanded {
                Some(self.offset_value_column(source))
            } else {
                None
            };
            return Ok(Some(ProjectionSource {
                alias: alias.name,
                direct_table: false,
                wildcard_table: false,
                struct_alias_collision: collision,
                next_token: alias.next_token,
                offset_value_column: value_column,
                start_token: source,
            }));
        }
        if first.kind != Kind::Ident && first.kind != Kind::Qident {
            return Ok(None);
        }
        let mut segments: Vec<String> = Vec::new();
        let mut end = source;
        while end < self.tokens.len() as i32 {
            let name = self.t7(end);
            if name.kind == Kind::Qident {
                segments.extend(name.val().split('.').map(str::to_string));
            } else if name.kind == Kind::Ident {
                segments.push(name.identifier_text().to_string());
            } else {
                break;
            }
            let dot = self.next_significant(end + 1, self.tokens.len() as i32);
            let after_dot = if dot < 0 {
                -1
            } else {
                self.next_significant(dot + 1, self.tokens.len() as i32)
            };
            if dot >= 0
                && self.t7(dot).is_punct(".")
                && after_dot >= 0
                && is_named(&self.t7(after_dot))
            {
                end = after_dot;
                continue;
            }
            end += 1;
            break;
        }
        let last = segments.last().expect("NoSuchElementException").clone();
        let alias = self.source_alias(end, Some(&last));
        let temporary = segments.len() == 1 && self.temporary_tables.contains(&segments[0])
            || segments.len() == 2
                && equals_ignore_case(&segments[0], "_SESSION")
                && self.temporary_tables.contains(&segments[1]);
        let direct =
            !temporary && (segments.len() > 1 || !self.cte_visible_at(&segments[0], source));
        let wildcard = direct && last.ends_with('*');
        Ok(Some(ProjectionSource {
            alias: alias.name,
            direct_table: direct,
            wildcard_table: wildcard,
            struct_alias_collision: false,
            next_token: alias.next_token,
            offset_value_column: None,
            start_token: source,
        }))
    }

    pub(crate) fn source_alias(&mut self, start: i32, implicit: Option<&str>) -> SourceAlias {
        let next = self.next_significant(start, self.tokens.len() as i32);
        if next < 0 {
            return SourceAlias {
                name: implicit.map(str::to_string),
                next_token: start,
            };
        }
        let n = self.t7(next);
        if n.is_keyword("AS") {
            let name = self.next_significant(next + 1, self.tokens.len() as i32);
            if name >= 0 && is_named(&self.t7(name)) {
                return SourceAlias {
                    name: Some(self.t7(name).identifier_text().to_string()),
                    next_token: name + 1,
                };
            }
        } else if (n.kind == Kind::Ident && !NON_ALIAS_KEYWORDS.contains(n.upper().as_str()))
            || n.kind == Kind::Qident
        {
            return SourceAlias {
                name: Some(n.identifier_text().to_string()),
                next_token: next + 1,
            };
        }
        SourceAlias {
            name: implicit.map(str::to_string),
            next_token: start,
        }
    }

    pub(crate) fn is_query(&mut self, start: i32, end: i32) -> Res<bool> {
        let first = self.next_non_space(start, end);
        if first < 0 {
            return Ok(false);
        }
        if starts_query(&self.t7(first)) {
            return Ok(true);
        }
        if !self.t7(first).is_punct("(") {
            return Ok(false);
        }
        let close = self.matching_paren(first)?;
        let next = self.next_significant(close + 1, end);
        Ok(next >= 0
            && (self.t7(next).is_keyword("UNION")
                || self.t7(next).is_keyword("INTERSECT")
                || self.t7(next).is_keyword("EXCEPT")))
    }

    pub(crate) fn has_table_alias(&mut self, start: i32, end: i32) -> bool {
        let next = self.next_significant(start, end);
        if next < 0 {
            return false;
        }
        let n = self.t7(next);
        if n.is_keyword("AS") {
            return true;
        }
        n.kind == Kind::Qident
            || n.kind == Kind::Ident && !NON_ALIAS_KEYWORDS.contains(n.upper().as_str())
    }

    pub(crate) fn is_preceded_by_dot(&mut self, index: i32) -> bool {
        let mut k = index - 1;
        while k >= 0 {
            let t = self.t7(k);
            if t.kind == Kind::Space {
                k -= 1;
                continue;
            }
            return t.is_punct(".");
        }
        false
    }

    pub(crate) fn is_projection_star(&mut self, index: i32) -> Res<bool> {
        let depth = self.parenthesis_depth(index)?;
        let select = self.preceding_select(index, depth)?;
        if select < 0 {
            return Ok(false);
        }
        for i in (select + 1)..index {
            if self.parenthesis_depth(i)? == depth && self.is_from_clause(i) {
                return Ok(false);
            }
        }
        let previous = self.previous_significant(index - 1);
        if previous >= 0
            && (self.t7(previous).is_keyword("STRUCT") || self.t7(previous).is_keyword("VALUE"))
        {
            let as_ = self.previous_significant_before(previous);
            if as_ >= 0
                && self.t7(as_).is_keyword("AS")
                && self.previous_significant_before(as_) == select
            {
                return Ok(true);
            }
        }
        Ok(previous == select
            || previous >= 0
                && (self.t7(previous).is_punct(".")
                    || self.t7(previous).is_punct(",")
                    || self.t7(previous).is_keyword("DISTINCT")
                    || self.t7(previous).is_keyword("ALL")))
    }
}

pub(crate) fn regex_literal(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('.', "\\.")
        .replace('^', "\\^")
        .replace('$', "\\$")
        .replace('|', "\\|")
        .replace('?', "\\?")
        .replace('*', "\\*")
        .replace('+', "\\+")
        .replace('(', "\\(")
        .replace(')', "\\)")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace('{', "\\{")
        .replace('}', "\\}")
}

impl<'a> Translator<'a> {
    pub(crate) fn render_table_path(
        &mut self,
        i: i32,
        end: i32,
        out: &mut String,
        range_variables: &mut IndexSet<String>,
    ) -> Res<i32> {
        if self.scalar_udf_body {
            self.scalar_udf_named_table_source = true;
        }
        let mut segments: Vec<String> = Vec::new();
        let mut k = i;
        while k < end {
            let t = self.t7(k);
            if t.kind == Kind::Qident {
                segments.extend(t.val().split('.').map(str::to_string));
            } else if t.kind == Kind::Ident {
                let mut segment = t.text.clone();
                if equals_ignore_case(&t.text, "region") {
                    let mut dash = self.next_significant(k + 1, end);
                    while dash >= 0
                        && self.t7(dash).is_punct("-")
                        && dash + 1 < end
                        && (self.t7(dash + 1).kind == Kind::Ident
                            || self.t7(dash + 1).kind == Kind::Number)
                    {
                        segment.push('-');
                        segment.push_str(&self.t7(dash + 1).text);
                        k = dash + 1;
                        dash = self.next_significant(k + 1, end);
                    }
                }
                segments.push(segment);
            } else {
                break;
            }
            let next = self.next_significant(k + 1, end);
            if next >= 0 && self.t7(next).is_punct(".") && next + 1 < end {
                let after_dot = self.next_significant(next + 1, end);
                if after_dot >= 0 && is_named(&self.t7(after_dot)) {
                    k = after_dot;
                    continue;
                }
            }
            k += 1;
            break;
        }

        let mut alias: Option<String> = None;
        let mut alias_end = k;
        let next = self.next_significant(k, end);
        if next >= 0 {
            let n = self.t7(next);
            if n.is_keyword("AS") {
                let name = self.next_significant(next + 1, end);
                if name >= 0 && is_named(&self.t7(name)) {
                    alias = Some(self.t7(name).identifier_text().to_string());
                    alias_end = name + 1;
                }
            } else if (n.kind == Kind::Ident
                && !NON_ALIAS_KEYWORDS.contains(n.upper().as_str())
                && !n.is_keyword("WITH"))
                || n.kind == Kind::Qident
            {
                alias = Some(n.identifier_text().to_string());
                alias_end = next + 1;
            }
        }

        let first = segments.first().expect("NoSuchElementException").clone();
        if segments.len() >= 2 && range_variables.contains(&first.to_lowercase()) {
            let element = alias
                .clone()
                .unwrap_or_else(|| segments.last().expect("non-empty").clone());
            out.push_str("UNNEST(");
            out.push_str(&quote_segments(&segments));
            out.push_str(") AS ");
            out.push_str(&quote_ident(&format!("_unnest_{element}")));
            out.push('(');
            out.push_str(&quote_ident(&element));
            out.push(')');
            return Ok(alias_end);
        }

        if let Some(schema_ref) = self.information_schema_ref(&segments)? {
            self.information_schema.insert(schema_ref.clone());
            out.push_str(&quote_ident(INFORMATION_SCHEMA));
            out.push('.');
            out.push_str(&quote_ident(&schema_ref.staged_name()));
            let name = alias.clone().unwrap_or_else(|| schema_ref.view.clone());
            range_variables.insert(name.to_lowercase());
            out.push_str(" AS ");
            out.push_str(&quote_ident(&name));
            return Ok(alias_end);
        }
        match self.resolve_table_2(&segments, i)? {
            None => {
                let name = segments.last().expect("non-empty").clone();
                out.push_str(&quote_ident(&name));
                range_variables.insert(name.to_lowercase());
            }
            Some(r) => {
                out.push_str(&quote_ident(&r.dataset_id));
                out.push('.');
                out.push_str(&quote_ident(&r.table_id));
                range_variables.insert(r.table_id.to_lowercase());
                self.tables.insert(r);
            }
        }
        if let Some(alias) = alias {
            range_variables.insert(alias.to_lowercase());
            out.push_str(" AS ");
            out.push_str(&quote_ident(&alias));
        }
        Ok(alias_end)
    }

    pub(crate) fn render_unnest(&mut self, i: i32, end: i32, out: &mut String) -> Res<i32> {
        let left_join = self.is_correlated_left_join(i);
        let open = self.next_significant(i + 1, end);
        if open < 0 || !self.t7(open).is_punct("(") {
            out.push_str(&self.t7(i).text);
            return Ok(i + 1);
        }
        let close = self.matching_paren(open)?;
        let array = self.render(open + 1, close)?;
        let next = self.next_significant(close + 1, end);
        let mut name_index = -1;
        if next >= 0 && self.t7(next).is_keyword("AS") {
            name_index = self.next_significant(next + 1, end);
        } else if next >= 0
            && ((self.t7(next).kind == Kind::Ident
                && !NON_ALIAS_KEYWORDS.contains(self.t7(next).upper().as_str()))
                || self.t7(next).kind == Kind::Qident)
        {
            name_index = next;
        }
        if name_index < 0 {
            if next >= 0 && self.t7(next).is_keyword("WITH") {
                let offset = self.unnest_offset(next, end)?;
                let n = self.generated_unnest_alias;
                self.generated_unnest_alias += 1;
                out.push_str(&format!(
                    "LATERAL (SELECT UNNEST([{}], max_depth := 2), {} - 1 AS {} FROM UNNEST({}) WITH ORDINALITY AS {}({}, {})) AS {}",
                    quote_ident("_value"),
                    quote_ident("_ordinality"),
                    quote_ident(&offset.name),
                    array,
                    quote_ident("_floci_offset"),
                    quote_ident("_value"),
                    quote_ident("_ordinality"),
                    quote_ident(&format!("_floci_unnest_{n}"))
                ));
                self.append_left_join_condition(out, offset.next_token, end, left_join);
                return Ok(offset.next_token);
            }
            if left_join {
                out.push_str("LATERAL ");
            }
            out.push_str(&format!("(SELECT UNNEST({array}, max_depth := 2))"));
            let is_merge_source = self
                .merge_unnest_source
                .as_ref()
                .is_some_and(|s| Rc::ptr_eq(s, &self.tokens[i as usize]));
            if is_merge_source {
                out.push_str(" AS ");
                out.push_str(&quote_ident(
                    self.merge_unnest_name
                        .as_deref()
                        .expect("merge unnest name"),
                ));
            } else {
                let n = self.generated_unnest_alias;
                self.generated_unnest_alias += 1;
                out.push_str(" AS ");
                out.push_str(&quote_ident(&format!("_floci_unnest_{n}")));
            }
            self.append_left_join_condition(out, close + 1, end, left_join);
            return Ok(close + 1);
        }
        if left_join {
            out.push_str("LATERAL ");
        }
        if is_named(&self.t7(name_index)) {
            let element = self.t7(name_index).identifier_text().to_string();
            let after = self.next_significant(name_index + 1, end);
            if after >= 0 && self.t7(after).is_keyword("WITH") {
                let offset = self.unnest_offset(after, end)?;
                if !left_join {
                    out.push_str("LATERAL ");
                }
                let value_column = self.offset_value_column(i);
                out.push_str(&format!(
                    "(SELECT {} AS {}, UNNEST([{}], max_depth := 2) AS {}, {} - 1 AS {} FROM UNNEST({}) WITH ORDINALITY AS {}({}, {})) AS {}",
                    quote_ident("_value"),
                    quote_ident(&value_column),
                    quote_ident("_value"),
                    quote_ident(&element),
                    quote_ident("_ordinality"),
                    quote_ident(&offset.name),
                    array,
                    quote_ident("_floci_offset"),
                    quote_ident("_value"),
                    quote_ident("_ordinality"),
                    quote_ident(&format!("_unnest_{element}"))
                ));
                self.append_left_join_condition(out, offset.next_token, end, left_join);
                return Ok(offset.next_token);
            }
            if self.is_explicit_struct_array(open, close) {
                let value_column = self.offset_value_column(i);
                out.push_str(&format!(
                    "(SELECT {} AS {}, UNNEST([{}], max_depth := 2) AS {} FROM UNNEST({}) AS {}({})) AS {}",
                    quote_ident("_value"),
                    quote_ident(&value_column),
                    quote_ident("_value"),
                    quote_ident(&element),
                    array,
                    quote_ident("_floci_value"),
                    quote_ident("_value"),
                    quote_ident(&format!("_unnest_{element}"))
                ));
                self.append_left_join_condition(out, name_index + 1, end, left_join);
                return Ok(name_index + 1);
            }
            out.push_str(&format!("UNNEST({array})"));
            out.push_str(&format!(
                " AS {}({})",
                quote_ident(&format!("_unnest_{element}")),
                quote_ident(&element)
            ));
            self.append_left_join_condition(out, name_index + 1, end, left_join);
            return Ok(name_index + 1);
        }
        out.push_str(&format!("UNNEST({array})"));
        self.append_left_join_condition(out, close + 1, end, left_join);
        Ok(close + 1)
    }

    pub(crate) fn offset_value_column(&mut self, source: i32) -> String {
        let token = self.t7(source);
        if let Some(existing) = self.offset_value_columns.get(&token) {
            return existing.clone();
        }
        let name = format!("_floci_offset_value_{}", self.offset_value_columns.0.len());
        self.offset_value_columns.insert(&token, name.clone());
        name
    }

    pub(crate) fn is_explicit_struct_array(&mut self, open: i32, close: i32) -> bool {
        let bracket = self.next_significant(open + 1, close);
        if bracket < 0 || !self.t7(bracket).is_punct("[") {
            return false;
        }
        let bracket_close = self.matching_bracket(bracket);
        let first_element = self.next_significant(bracket + 1, bracket_close);
        first_element >= 0 && self.t7(first_element).is_keyword("STRUCT")
    }

    pub(crate) fn unnest_offset(&mut self, with: i32, end: i32) -> Res<UnnestOffset> {
        let offset = self.next_significant(with + 1, end);
        if offset < 0 || !self.t7(offset).is_keyword("OFFSET") {
            return Err(invalid_query("Expected OFFSET after WITH in UNNEST"));
        }
        let candidate = self.next_significant(offset + 1, end);
        if candidate >= 0 && self.t7(candidate).is_keyword("AS") {
            let alias = self.next_significant(candidate + 1, end);
            if alias < 0 || !is_named(&self.t7(alias)) {
                return Err(invalid_query(
                    "Expected an alias after AS in UNNEST WITH OFFSET",
                ));
            }
            return Ok(UnnestOffset {
                name: self.t7(alias).identifier_text().to_string(),
                next_token: alias + 1,
            });
        }
        if candidate >= 0 && {
            let c = self.t7(candidate);
            c.kind == Kind::Qident
                || c.kind == Kind::Ident && !NON_ALIAS_KEYWORDS.contains(c.upper().as_str())
        } {
            return Ok(UnnestOffset {
                name: self.t7(candidate).identifier_text().to_string(),
                next_token: candidate + 1,
            });
        }
        Ok(UnnestOffset {
            name: "offset".to_string(),
            next_token: offset + 1,
        })
    }

    pub(crate) fn is_correlated_left_join(&mut self, unnest: i32) -> bool {
        let join = self.previous_significant(unnest - 1);
        if join < 0 || !self.t7(join).is_keyword("JOIN") {
            return false;
        }
        let mut modifier = self.previous_significant(join - 1);
        if modifier >= 0 && self.t7(modifier).is_keyword("OUTER") {
            modifier = self.previous_significant(modifier - 1);
        }
        modifier >= 0 && self.t7(modifier).is_keyword("LEFT")
    }

    pub(crate) fn previous_significant(&mut self, index: i32) -> i32 {
        let mut k = index;
        while k >= 0 {
            if self.t7(k).kind != Kind::Space {
                return k;
            }
            k -= 1;
        }
        -1
    }

    pub(crate) fn append_left_join_condition(
        &mut self,
        out: &mut String,
        after_unnest: i32,
        end: i32,
        left_join: bool,
    ) {
        if !left_join {
            return;
        }
        let next = self.next_significant(after_unnest, end);
        if next < 0 || !(self.t7(next).is_keyword("ON") || self.t7(next).is_keyword("USING")) {
            out.push_str(" ON TRUE");
        }
    }

    pub(crate) fn information_schema_ref(&mut self, segments: &[String]) -> Res<Option<InfoRef>> {
        let mut marker: i32 = -1;
        for (n, segment) in segments.iter().enumerate() {
            if equals_ignore_case(segment, "INFORMATION_SCHEMA") {
                marker = n as i32;
            }
        }
        if marker < 0 {
            return Ok(None);
        }
        let joined = segments.join(".");
        if marker != segments.len() as i32 - 2 {
            return Err(invalid_query(format!(
                "Invalid INFORMATION_SCHEMA reference {joined}"
            )));
        }
        let view = segments.last().expect("non-empty").clone();
        if !info_is_view(&view) {
            return Err(invalid_query(format!(
                "INFORMATION_SCHEMA.{view} is not supported by the floci BigQuery emulator (view names are case-sensitive); supported views: SCHEMATA, TABLES, COLUMNS, COLUMN_FIELD_PATHS, TABLE_OPTIONS, VIEWS, PARTITIONS."
            )));
        }
        let qualifiers = &segments[..marker as usize];
        if qualifiers.len() > 2 {
            return Err(invalid_query(format!(
                "Invalid INFORMATION_SCHEMA reference {joined}"
            )));
        }
        let project_id = self.project_id.as_deref();
        if qualifiers.len() == 2 && Some(qualifiers[0].as_str()) != project_id {
            return Err(invalid_query(format!(
                "Cross-project queries are not supported by the floci BigQuery emulator: {joined}"
            )));
        }
        let in_job_project = if qualifiers.len() == 1 {
            !info_region_only(&view) || Some(qualifiers[0].as_str()) != project_id
        } else {
            qualifiers.is_empty() && info_region_only(&view)
        };
        if in_job_project && self.job_project_id != self.project_id {
            return Err(invalid_query(format!(
                "Cross-project queries are not supported by the floci BigQuery emulator: {}.{joined}",
                self.job_project_id.as_deref().unwrap_or("null")
            )));
        }
        let scope = qualifiers.last().cloned();
        if let Some(scope) = &scope
            && scope.to_lowercase().starts_with("region-")
        {
            if info_dataset_only(&view) {
                return Err(invalid_query(format!(
                    "INFORMATION_SCHEMA.{view} needs a dataset qualifier; region qualifiers are not supported"
                )));
            }
            return Ok(Some(InfoRef {
                view,
                dataset: None,
                region: Some(jsub_from(scope, jlen("region-"))),
            }));
        }
        if info_region_only(&view) {
            if qualifiers.len() == 2 || scope.as_deref().is_some_and(|s| Some(s) != project_id) {
                return Err(invalid_query(format!(
                    "INFORMATION_SCHEMA.{view} takes a project or region qualifier, not a dataset"
                )));
            }
            return Ok(Some(InfoRef {
                view,
                dataset: None,
                region: Some("us".to_string()),
            }));
        }
        let dataset = scope.or_else(|| self.default_dataset_id.clone());
        match dataset {
            Some(d) if !jis_blank(&d) => Ok(Some(InfoRef {
                view,
                dataset: Some(d),
                region: None,
            })),
            _ => Err(invalid_query(format!(
                "INFORMATION_SCHEMA.{view} needs a dataset or region qualifier"
            ))),
        }
    }

    pub(crate) fn resolve_table_1(&mut self, segments: &[String]) -> Res<Option<TableRef>> {
        self.resolve_table_2(segments, -1)
    }

    pub(crate) fn resolve_table_2(
        &mut self,
        segments: &[String],
        position: i32,
    ) -> Res<Option<TableRef>> {
        validate_wildcard(segments)?;
        let joined = segments.join(".");
        if segments.len() == 1 {
            let name = &segments[0];
            if position >= 0 && self.cte_visible_at(name, position) {
                return Ok(None);
            }
            if self.temporary_tables.contains(name) {
                return Ok(None);
            }
            return match &self.default_dataset_id {
                Some(d) if !jis_blank(d) => Ok(Some(TableRef {
                    dataset_id: d.clone(),
                    table_id: name.clone(),
                })),
                _ => Err(invalid_query(format!(
                    "Table name \"{name}\" missing dataset while no default dataset is set in the request."
                ))),
            };
        }
        if segments.len() == 2 {
            if equals_ignore_case(&segments[0], "_SESSION") {
                if self.temporary_tables.contains(&segments[1]) {
                    return Ok(None);
                }
                return Err(not_found(format!(
                    "Not found: Dataset {}:_SESSION was not found",
                    self.session_dataset_project().as_deref().unwrap_or("null")
                )));
            }
            if self.job_project_id != self.project_id {
                return Err(invalid_query(format!(
                    "Cross-project queries are not supported by the floci BigQuery emulator: {}.{joined}",
                    self.job_project_id.as_deref().unwrap_or("null")
                )));
            }
            return Ok(Some(TableRef {
                dataset_id: segments[0].clone(),
                table_id: segments[1].clone(),
            }));
        }
        if segments.len() == 3 {
            if Some(segments[0].as_str()) != self.project_id.as_deref() {
                return Err(invalid_query(format!(
                    "Cross-project queries are not supported by the floci BigQuery emulator: {joined}"
                )));
            }
            return Ok(Some(TableRef {
                dataset_id: segments[1].clone(),
                table_id: segments[2].clone(),
            }));
        }
        Err(invalid_query(format!(
            "Unsupported table reference {joined} (INFORMATION_SCHEMA is not emulated)."
        )))
    }
}

pub(crate) fn validate_wildcard(segments: &[String]) -> Res<()> {
    let wildcards = segments.iter().filter(|s| s.contains('*')).count();
    if wildcards == 0 {
        return Ok(());
    }
    let last = segments.last().expect("NoSuchElementException");
    if wildcards != 1
        || jindex_of(last, "*", 0) < 0
        || !last.ends_with('*')
        || jlen(last) == 1
        || jindex_of(last, "*", 0) != jlen(last) - 1
    {
        return Err(invalid_query(format!(
            "Wildcard table references must contain one terminal '*' after a non-empty prefix: {}",
            segments.join(".")
        )));
    }
    Ok(())
}
