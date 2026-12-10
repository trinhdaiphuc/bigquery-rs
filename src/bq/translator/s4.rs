use super::*;
use crate::bq::meta::quote_ident;

fn token_index(tokens: &[Tok], token: &Tok) -> i32 {
    tokens
        .iter()
        .position(|t| Rc::ptr_eq(t, token))
        .map_or(-1, |p| p as i32)
}

#[derive(Debug, Clone)]
pub(crate) struct RewrittenTail {
    pub(crate) inside: Vec<Tok>,
    pub(crate) outside: Vec<Tok>,
    pub(crate) removed: i32,
}

#[derive(Debug, Clone)]
pub(crate) struct PathTail {
    pub(crate) text: String,
    pub(crate) last_index: i32,
}

#[derive(Debug, Clone)]
pub(crate) struct StructStarSources {
    pub(crate) columns_by_alias: IndexMap<String, IndexSet<String>>,
    pub(crate) aliases: IndexSet<String>,
    pub(crate) range_variables: IndexSet<String>,
    pub(crate) using_sources: IndexMap<String, Vec<String>>,
    pub(crate) all_known: bool,
}

impl StructStarSources {
    pub(crate) fn without(&self, shadowed: &IndexSet<String>) -> StructStarSources {
        if shadowed.is_empty() {
            return self.clone();
        }
        let mut columns = IndexMap::new();
        for (key, value) in &self.columns_by_alias {
            if !shadowed.contains(key) {
                columns.insert(key.clone(), value.clone());
            }
        }
        let remaining: IndexSet<String> = self
            .aliases
            .iter()
            .filter(|a| !shadowed.contains(*a))
            .cloned()
            .collect();
        let remaining_ranges: IndexSet<String> = self
            .range_variables
            .iter()
            .filter(|a| !shadowed.contains(*a))
            .cloned()
            .collect();
        StructStarSources {
            columns_by_alias: columns,
            aliases: remaining,
            range_variables: remaining_ranges,
            using_sources: self.using_sources.clone(),
            all_known: self.all_known,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StructProjection {
    pub(crate) alias: String,
    pub(crate) tokens: Vec<Tok>,
}

#[derive(Debug, Clone)]
pub(crate) struct ItemColumn {
    pub(crate) path: String,
    pub(crate) name: String,
}

#[derive(Debug, Clone)]
pub(crate) struct SourceReference {
    pub(crate) qualifier: String,
    pub(crate) column: String,
    pub(crate) alias: String,
    pub(crate) expression: Option<String>,
}

impl SourceReference {
    pub(crate) fn new(qualifier: String, column: String, alias: String) -> Self {
        Self {
            qualifier,
            column,
            alias,
            expression: None,
        }
    }

    pub(crate) fn path(&self) -> String {
        match &self.expression {
            Some(expression) => expression.clone(),
            None => format!(
                "{}.{}",
                quote_ident(&self.qualifier),
                quote_ident(&self.column)
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PivotShape {
    pub(crate) remaining: Vec<String>,
    pub(crate) generated: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub(crate) struct UnpivotFields {
    pub(crate) fields: Vec<String>,
    pub(crate) positions: Vec<i32>,
}

#[derive(Debug, Clone)]
pub(crate) struct StarColumn {
    pub(crate) name: String,
    pub(crate) reference: Vec<Tok>,
}

#[derive(Debug, Clone)]
pub(crate) struct StarShape {
    pub(crate) columns: Vec<StarColumn>,
    pub(crate) qualified: bool,
}

pub(crate) static STRUCT_STAR_CLAUSES: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    [
        "WHERE", "GROUP", "HAVING", "QUALIFY", "WINDOW", "ORDER", "LIMIT", "OFFSET",
    ]
    .into_iter()
    .collect()
});

pub(crate) const INDEXED_AGGREGATE_PREFIX: &str = "list_transform([struct_pack(a := ";

pub(crate) const ALL: &str = "ALL";

pub(crate) static STRUCT_STAR_SYNTAX_WORDS: LazyLock<IndexSet<String>> =
    LazyLock::new(struct_star_syntax_words);

pub(crate) static WINDOW_TAIL_WORDS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    [
        "FIRST",
        "LAST",
        "ROW",
        "RANK",
        "DENSE_RANK",
        "PERCENT_RANK",
        "CUME_DIST",
        "NTILE",
        "LAG",
        "LEAD",
    ]
    .into_iter()
    .collect()
});

pub(crate) static STRUCT_STAR_WRAPPER_TYPES: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| {
        [
            "DATE",
            "DATETIME",
            "TIME",
            "TIMESTAMP",
            "NUMERIC",
            "BIGNUMERIC",
            "BIGDECIMAL",
            "DECIMAL",
            "JSON",
            "BYTES",
            "BOOL",
            "BOOLEAN",
            "INT64",
            "FLOAT64",
            "STRING",
            "GEOGRAPHY",
            "RANGE",
        ]
        .into_iter()
        .collect()
    });

pub(crate) static STRUCT_STAR_AGGREGATES: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    [
        "COUNT",
        "COUNTIF",
        "SUM",
        "AVG",
        "MIN",
        "MAX",
        "ANY_VALUE",
        "ARRAY_AGG",
        "STRING_AGG",
        "LOGICAL_AND",
        "LOGICAL_OR",
        "BIT_AND",
        "BIT_OR",
        "BIT_XOR",
        "APPROX_COUNT_DISTINCT",
        "APPROX_QUANTILES",
        "APPROX_TOP_COUNT",
        "APPROX_TOP_SUM",
        "STDDEV",
        "STDDEV_POP",
        "STDDEV_SAMP",
        "VAR_POP",
        "VAR_SAMP",
        "VARIANCE",
        "CORR",
        "COVAR_POP",
        "COVAR_SAMP",
    ]
    .into_iter()
    .collect()
});

pub(crate) static HLL_COUNT_AGGREGATES: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| ["INIT", "MERGE", "MERGE_PARTIAL"].into_iter().collect());

pub(crate) fn struct_star_syntax_words() -> IndexSet<String> {
    let mut words: IndexSet<String> = GOOGLESQL_RESERVED.iter().map(|w| w.to_string()).collect();
    for w in [
        "MICROSECOND",
        "MILLISECOND",
        "SECOND",
        "MINUTE",
        "HOUR",
        "DAY",
        "WEEK",
        "MONTH",
        "QUARTER",
        "YEAR",
        "MICROSECONDS",
        "MILLISECONDS",
        "SECONDS",
        "MINUTES",
        "HOURS",
        "DAYS",
        "WEEKS",
        "MONTHS",
        "QUARTERS",
        "YEARS",
        "DAYOFWEEK",
        "DAYOFYEAR",
        "WEEKDAY",
        "ISOWEEK",
        "ISOYEAR",
        "INT64",
        "FLOAT64",
        "STRING",
        "BYTES",
        "BOOL",
        "BOOLEAN",
        "NUMERIC",
        "BIGNUMERIC",
        "DATE",
        "DATETIME",
        "TIME",
        "TIMESTAMP",
        "JSON",
        "GEOGRAPHY",
        "RECORD",
        "NULL",
        "TRUE",
        "FALSE",
    ] {
        words.insert(w.to_string());
    }
    words
}

pub(crate) fn without_leading_space(tokens: &[Tok]) -> Vec<Tok> {
    let mut start = 0;
    while start < tokens.len() && tokens[start].kind == Kind::Space {
        start += 1;
    }
    tokens[start..].to_vec()
}

pub(crate) fn without_trailing_space(tokens: &[Tok]) -> Vec<Tok> {
    let mut end = tokens.len();
    while end > 0 && tokens[end - 1].kind == Kind::Space {
        end -= 1;
    }
    tokens[..end].to_vec()
}

pub(crate) fn lowercased_names(names: &IndexSet<String>) -> IndexSet<String> {
    let mut lowered = IndexSet::new();
    for name in names {
        lowered.insert(name.to_lowercase());
    }
    lowered
}

pub(crate) fn generated_aliases(
    source_references: &IndexMap<String, SourceReference>,
) -> Vec<String> {
    let mut aliases = Vec::new();
    for reference in source_references.values() {
        aliases.push(reference.alias.clone());
    }
    aliases
}

pub(crate) fn suffixed_name(name: &str, taken: &mut IndexSet<String>) -> String {
    let mut suffix = 1;
    loop {
        let candidate = format!("{name}_{suffix}");
        suffix += 1;
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
    }
}

pub(crate) fn positional_column(position: i32, name: &str) -> Vec<Tok> {
    vec![
        Token::raw(format!("#{position}")),
        space(),
        Token::new(Kind::Ident, "AS", Some("AS".to_string())),
        space(),
        Token::new(Kind::Qident, quote_ident(name), Some(name.to_string())),
    ]
}

pub(crate) fn space() -> Tok {
    Token::new(Kind::Space, " ", Some(" ".to_string()))
}

pub(crate) fn comma_separator() -> Vec<Tok> {
    vec![Token::new(Kind::Punct, ",", Some(",".to_string())), space()]
}

pub(crate) fn written_output_names(
    sibling_names: &[String],
    star_fields: Option<&IndexSet<String>>,
    star_item: i32,
) -> Option<Vec<String>> {
    let star_fields = star_fields?;
    let mut written = Vec::new();
    for (index, name) in sibling_names.iter().enumerate() {
        if index as i32 == star_item {
            written.extend(star_fields.iter().cloned());
        } else {
            written.push(name.clone());
        }
    }
    Some(written)
}

pub(crate) fn star_column_names(columns: &[StarColumn]) -> Vec<String> {
    let mut names = Vec::with_capacity(columns.len());
    for column in columns {
        names.push(column.name.clone());
    }
    names
}

pub(crate) fn position_reference(position: i32) -> Vec<Tok> {
    vec![Token::raw(format!("#{position}"))]
}

pub(crate) fn name_reference(name: &str) -> Vec<Tok> {
    vec![Token::new(
        Kind::Qident,
        quote_ident(name),
        Some(name.to_string()),
    )]
}

pub(crate) fn aliased_column(reference: &[Tok], name: &str) -> Vec<Tok> {
    let mut out = reference.to_vec();
    out.push(space());
    out.push(Token::new(Kind::Ident, "AS", Some("AS".to_string())));
    out.push(space());
    out.push(Token::new(
        Kind::Qident,
        quote_ident(name),
        Some(name.to_string()),
    ));
    out
}

impl<'a> Translator<'a> {
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn struct_star_flat_expression_11(
        &mut self,
        start: i32,
        end: i32,
        target_start: i32,
        target_dot: i32,
        sources: &StructStarSources,
        alias_names: &IndexSet<String>,
        item_columns: &[ItemColumn],
        clauses: bool,
        source_references: &mut IndexMap<String, SourceReference>,
        struct_projections: &mut IndexMap<String, StructProjection>,
        substitutions: &mut [i32],
    ) -> Res<Vec<Tok>> {
        self.struct_star_flat_expression_12(
            start,
            end,
            target_start,
            target_dot,
            sources,
            alias_names,
            item_columns,
            clauses,
            source_references,
            struct_projections,
            substitutions,
            false,
        )
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn struct_star_flat_expression_12(
        &mut self,
        start: i32,
        end: i32,
        target_start: i32,
        target_dot: i32,
        sources: &StructStarSources,
        alias_names: &IndexSet<String>,
        item_columns: &[ItemColumn],
        clauses: bool,
        source_references: &mut IndexMap<String, SourceReference>,
        struct_projections: &mut IndexMap<String, StructProjection>,
        substitutions: &mut [i32],
        nested: bool,
    ) -> Res<Vec<Tok>> {
        let target = self.significant_2(target_start, target_dot);
        let mut out = Vec::new();
        let target_in_scope = self.target_path_in_scope(target_start, target_dot, sources, nested);
        let mut i = start - 1;
        loop {
            i += 1;
            if i >= end {
                break;
            }
            let matched = if target_in_scope {
                self.match_path(i, end, &target)
            } else {
                -1
            };
            if matched >= 0 {
                let dot = self.next_significant(matched, end);
                let field = if dot < 0 {
                    -1
                } else {
                    self.next_significant(dot + 1, end)
                };
                if dot >= 0
                    && self.tokens[dot as usize].is_punct(".")
                    && field >= 0
                    && is_name(&self.tokens[field as usize])
                {
                    out.push(Token::raw(quote_ident(
                        self.tokens[field as usize].identifier_text(),
                    )));
                    substitutions[0] += 1;
                    i = field;
                    continue;
                }
                let whole =
                    self.whole_struct_reference(target_start, target_dot, struct_projections);
                out.push(Token::raw(quote_ident(&whole)));
                substitutions[0] += 1;
                i = matched - 1;
                continue;
            }
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(") {
                let nested_end = self.nested_query_close(i, end)?;
                if nested_end >= 0 {
                    out.push(token);
                    let shadowed = self.nested_aliases(i + 1, nested_end)?;
                    let inner = sources.without(&shadowed);
                    out.extend(self.struct_star_flat_expression_12(
                        i + 1,
                        nested_end,
                        target_start,
                        target_dot,
                        &inner,
                        alias_names,
                        item_columns,
                        clauses,
                        source_references,
                        struct_projections,
                        substitutions,
                        true,
                    )?);
                    out.push(self.tokens[nested_end as usize].clone());
                    i = nested_end;
                    continue;
                }
            }
            let previous = self.significant_before(i);
            let names_output = previous >= 0 && self.tokens[previous as usize].is_keyword("AS");
            if is_name(&token) && !self.is_preceded_by_dot(i) && !names_output {
                let qualifier = token.identifier_text().to_string();
                let lower = qualifier.to_lowercase();
                let dot = self.next_significant(i + 1, end);
                let column = if dot < 0 {
                    -1
                } else {
                    self.next_significant(dot + 1, end)
                };
                let qualified = dot >= 0
                    && self.tokens[dot as usize].is_punct(".")
                    && column >= 0
                    && is_name(&self.tokens[column as usize])
                    && sources.aliases.contains(&lower)
                    && !sources.range_variables.contains(&lower);
                if qualified {
                    let column_name = self.tokens[column as usize].identifier_text().to_string();
                    let path = self.projected_path(
                        &qualifier,
                        &column_name,
                        column,
                        end,
                        sources,
                        item_columns,
                        source_references,
                    )?;
                    out.push(Token::raw(path));
                    substitutions[0] += 1;
                    i = self.path_end(column, end);
                    continue;
                }
                let after = self.next_significant(i + 1, end);
                let call = after >= 0 && self.tokens[after as usize].is_punct("(");
                if !nested && !call && !self.in_syntax_role(i, end) && !alias_names.contains(&lower)
                {
                    if let Some(reference) =
                        self.bare_source_reference(sources, &qualifier, source_references)
                    {
                        let tail = self.path_tail(after, end);
                        out.push(Token::raw(quote_ident(&reference) + &tail.text));
                        substitutions[0] += 1;
                        i = if tail.last_index < 0 {
                            i
                        } else {
                            tail.last_index
                        };
                        continue;
                    }
                    let row_value = if clauses {
                        None
                    } else {
                        self.from_row_value(i, end, sources, struct_projections)
                    };
                    if let Some(row_value) = row_value {
                        out.push(Token::raw(row_value.text));
                        substitutions[0] += 1;
                        i = row_value.last_index;
                        continue;
                    }
                    if !clauses
                        && sources.all_known
                        && !STRUCT_STAR_SYNTAX_WORDS.contains(&token.upper())
                    {
                        return Err(invalid_query(format!("Unrecognized name: {qualifier}")));
                    }
                }
            }
            out.push(token);
        }
        Ok(out)
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn rewrite_struct_star_clauses(
        &mut self,
        tail_start: i32,
        end: i32,
        query_depth: i32,
        hoist_order: bool,
        target_start: i32,
        target_dot: i32,
        replace_open: i32,
        replace_close: i32,
        rename_targets: &IndexMap<String, String>,
        sources: &StructStarSources,
        item_columns: &[ItemColumn],
        source_references: &mut IndexMap<String, SourceReference>,
        struct_projections: &mut IndexMap<String, StructProjection>,
        replaced_names: &IndexSet<String>,
        star_fields: Option<&IndexSet<String>>,
        inner_names: &[Option<String>],
    ) -> Res<RewrittenTail> {
        let mut end = end;
        let mut keywords: Vec<i32> = Vec::new();
        for i in tail_start..end {
            let previous = self.significant_before(i);
            let named = self.is_preceded_by_dot(i)
                || previous >= 0
                    && (self.tokens[previous as usize].is_punct(".")
                        || self.tokens[previous as usize].is_keyword("AS"));
            if self.parenthesis_depth(i)? == query_depth
                && self.tokens[i as usize].kind == Kind::Ident
                && !named
                && self.starts_struct_star_clause(i)
            {
                keywords.push(i);
            }
        }
        let mut order_start = -1;
        let mut order_body_start = -1;
        let mut order_end = -1;
        let mut limit_start = -1;
        let mut removed_total = 0;
        for index in 0..keywords.len() {
            let keyword = keywords[index];
            let clause_end = if index + 1 < keywords.len() {
                keywords[index + 1]
            } else {
                end
            };
            let name = self.tokens[keyword as usize].upper();
            if name == "LIMIT" || name == "OFFSET" {
                limit_start = if limit_start < 0 {
                    keyword
                } else {
                    limit_start
                };
                continue;
            }
            if !["GROUP", "HAVING", "QUALIFY", "ORDER"].contains(&name.as_str()) {
                continue;
            }
            let mut body_start = keyword + 1;
            if name == "GROUP" || name == "ORDER" {
                let by = self.next_significant(keyword + 1, clause_end);
                if by < 0 || !self.tokens[by as usize].is_keyword("BY") {
                    return Err(self.unsupported_struct_star_exclusion());
                }
                body_start = by + 1;
            }
            if name == "GROUP" && self.only(body_start, clause_end).as_deref() == Some(ALL) {
                return Err(self.unsupported_struct_star_exclusion());
            }
            self.rewrite_renamed_output_references(body_start, clause_end, rename_targets);
            if name == "GROUP" {
                for range in self.top_level_ranges(body_start, clause_end, query_depth)? {
                    if self.is_column_position(range[0], range[1]) {
                        return Err(self.unsupported_struct_star_exclusion());
                    }
                }
            }
            if name == "ORDER" {
                order_start = keyword;
                order_body_start = body_start;
                order_end = clause_end;
            }
        }
        if order_start >= 0 {
            let order_items = self.top_level_ranges(order_body_start, order_end, query_depth)?;
            let mut any_positional = false;
            for range in &order_items {
                if self.is_column_position(range[0], range[1]) {
                    any_positional = true;
                    break;
                }
            }
            let mut all_positional = !order_items.is_empty();
            if all_positional {
                for range in &order_items {
                    if !self.is_column_position(range[0], range[1]) {
                        all_positional = false;
                        break;
                    }
                }
            }
            if hoist_order {
                let source_aliases = self.struct_star_from_aliases(tail_start, end, query_depth)?;
                let mut removed = 0;
                for index in (0..order_items.len()).rev() {
                    let range = &order_items[index];
                    if self.is_column_position(range[0], range[1]) {
                        continue;
                    }
                    if self.is_bare_reference(range[0], range[1]) {
                        let first = self.next_significant(range[0], range[1]);
                        let name = self.tokens[first as usize].identifier_text().to_string();
                        let output = inner_names.iter().any(|inner| {
                            inner
                                .as_deref()
                                .is_some_and(|n| equals_ignore_case(n, &name))
                        });
                        if !output && star_fields.is_some_and(|f| !f.contains(&name.to_lowercase()))
                            && let Some(reference) =
                                self.bare_source_reference(sources, &name, source_references)
                            {
                                self.tokens[first as usize] = Token::raw(quote_ident(&reference));
                            }
                        continue;
                    }
                    let mut dropped = self.rewrite_struct_field_order_item(
                        range[0],
                        range[1],
                        target_start,
                        target_dot,
                        replaced_names,
                        struct_projections,
                    );
                    if dropped < 0 {
                        let replaced_path = self.rewrite_replaced_field_path_order_item(
                            range[0],
                            range[1],
                            replace_open,
                            replace_close,
                            target_start,
                            target_dot,
                            sources,
                            item_columns,
                            source_references,
                            struct_projections,
                        )?;
                        if let Some(replaced_path) = replaced_path {
                            removed += replaced_path.removed;
                            continue;
                        }
                        dropped = self.rewrite_qualified_order_item(
                            range[0],
                            range[1],
                            &source_aliases,
                            sources,
                            item_columns,
                            source_references,
                        )?;
                        if dropped < 0 {
                            dropped = self.rewrite_bare_source_path_order_item(
                                range[0],
                                range[1],
                                sources,
                                star_fields,
                                inner_names,
                                source_references,
                            );
                        }
                    }
                    if dropped > 0 {
                        removed += dropped;
                    }
                }
                order_end -= removed;
                if limit_start >= 0 {
                    limit_start -= removed;
                }
                removed_total += removed;
                end -= removed;
            } else {
                if any_positional && !all_positional {
                    return Err(self.unsupported_struct_star_exclusion());
                }
                if !all_positional {
                    order_start = -1;
                }
            }
        }
        let inside_end = if limit_start < 0 { end } else { limit_start };
        let mut inside = Vec::new();
        if order_start >= 0 {
            inside.extend_from_slice(&self.tokens[tail_start as usize..order_start as usize]);
            inside.extend_from_slice(&self.tokens[order_end as usize..inside_end as usize]);
        } else {
            inside.extend_from_slice(&self.tokens[tail_start as usize..inside_end as usize]);
        }
        let mut outside = Vec::new();
        if order_start >= 0 {
            outside.extend_from_slice(&self.tokens[order_start as usize..order_end as usize]);
        }
        if limit_start >= 0 {
            outside.extend_from_slice(&self.tokens[limit_start as usize..end as usize]);
        }
        Ok(RewrittenTail {
            inside,
            outside,
            removed: removed_total,
        })
    }

    pub(crate) fn starts_struct_star_clause(&mut self, index: i32) -> bool {
        let token = self.tokens[index as usize].clone();
        if !STRUCT_STAR_CLAUSES.contains(token.upper().as_str()) {
            return false;
        }
        let previous = self.significant_before(index);
        !token.is_keyword("OFFSET")
            || previous < 0
            || !self.tokens[previous as usize].is_keyword("WITH")
    }

    pub(crate) fn only(&mut self, start: i32, end: i32) -> Option<String> {
        let item = self.significant_2(start, end);
        if item.len() == 1 {
            Some(item[0].upper())
        } else {
            None
        }
    }

    pub(crate) fn top_level_ranges(
        &mut self,
        start: i32,
        end: i32,
        depth: i32,
    ) -> Res<Vec<Vec<i32>>> {
        let mut ranges = Vec::new();
        let mut item_start = start;
        for i in start..end {
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_punct(",") {
                ranges.push(vec![item_start, i]);
                item_start = i + 1;
            }
        }
        ranges.push(vec![item_start, end]);
        Ok(ranges)
    }

    pub(crate) fn is_column_position(&mut self, start: i32, end: i32) -> bool {
        let item = self.significant_2(start, end);
        if item.is_empty()
            || item[0].kind != Kind::Number
            || item[0].text.is_empty()
            || !item[0].text.chars().all(|c| c.is_ascii_digit())
        {
            return false;
        }
        item[1..].iter().all(is_order_modifier)
    }

    pub(crate) fn is_bare_reference(&mut self, start: i32, end: i32) -> bool {
        let item = self.significant_2(start, end);
        if item.is_empty() || (item[0].kind != Kind::Ident && item[0].kind != Kind::Qident) {
            return false;
        }
        item[1..].iter().all(is_order_modifier)
    }

    pub(crate) fn struct_star_from_aliases(
        &mut self,
        tail_start: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<IndexSet<String>> {
        let mut aliases = IndexSet::new();
        for i in tail_start..end {
            if self.parenthesis_depth(i)? != query_depth || !self.is_from_clause(i) {
                continue;
            }
            for source in self.projection_sources(i, query_depth)? {
                if let Some(alias) = &source.alias {
                    aliases.insert(alias.to_lowercase());
                }
            }
            break;
        }
        Ok(aliases)
    }

    pub(crate) fn rewrite_qualified_order_item(
        &mut self,
        start: i32,
        end: i32,
        source_aliases: &IndexSet<String>,
        sources: &StructStarSources,
        item_columns: &[ItemColumn],
        source_references: &mut IndexMap<String, SourceReference>,
    ) -> Res<i32> {
        let first = self.next_significant(start, end);
        let dot = if first < 0 {
            -1
        } else {
            self.next_significant(first + 1, end)
        };
        let column = if dot < 0 {
            -1
        } else {
            self.next_significant(dot + 1, end)
        };
        if first < 0
            || !is_name(&self.tokens[first as usize])
            || dot < 0
            || !self.tokens[dot as usize].is_punct(".")
            || column < 0
            || !is_name(&self.tokens[column as usize])
            || !source_aliases
                .contains(&self.tokens[first as usize].identifier_text().to_lowercase())
        {
            return Ok(-1);
        }
        let last = self.path_end(column, end);
        for token in self.significant_2(last + 1, end) {
            if !is_order_modifier(&token) {
                return Ok(-1);
            }
        }
        let qualifier = self.tokens[first as usize].identifier_text().to_string();
        let column_name = self.tokens[column as usize].identifier_text().to_string();
        let replacement = self.source_column_reference(
            &qualifier,
            &column_name,
            sources,
            item_columns,
            source_references,
        )?;
        let column_token = self.tokens[column as usize].clone();
        let mut first_token = start;
        while first_token < end && self.tokens[first_token as usize].kind == Kind::Space {
            first_token += 1;
        }
        for i in first_token..end {
            if Rc::ptr_eq(&self.tokens[i as usize], &column_token) {
                self.tokens.drain(first_token as usize..i as usize);
                self.tokens[first_token as usize] = Token::raw(quote_ident(&replacement));
                return Ok(i - first_token);
            }
        }
        Ok(-1)
    }

    pub(crate) fn rewrite_bare_source_path_order_item(
        &mut self,
        start: i32,
        end: i32,
        sources: &StructStarSources,
        star_fields: Option<&IndexSet<String>>,
        inner_names: &[Option<String>],
        source_references: &mut IndexMap<String, SourceReference>,
    ) -> i32 {
        let first = self.next_significant(start, end);
        if first < 0 || !is_name(&self.tokens[first as usize]) || self.is_preceded_by_dot(first) {
            return -1;
        }
        let dot = self.next_significant(first + 1, end);
        let field = if dot < 0 {
            -1
        } else {
            self.next_significant(dot + 1, end)
        };
        if dot < 0
            || !self.tokens[dot as usize].is_punct(".")
            || field < 0
            || !is_name(&self.tokens[field as usize])
        {
            return -1;
        }
        let last = self.path_end(field, end);
        for token in self.significant_2(last + 1, end) {
            if !is_order_modifier(&token) {
                return -1;
            }
        }
        let name = self.tokens[first as usize].identifier_text().to_string();
        let output = inner_names.iter().any(|inner| {
            inner
                .as_deref()
                .is_some_and(|n| equals_ignore_case(n, &name))
        });
        if output || star_fields.is_some_and(|f| f.contains(&name.to_lowercase())) {
            return -1;
        }
        let Some(reference) = self.bare_source_reference(sources, &name, source_references) else {
            return -1;
        };
        self.tokens[first as usize] = Token::raw(quote_ident(&reference));
        0
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn struct_star_replacement(
        &mut self,
        open: i32,
        close: i32,
        target_start: i32,
        target_dot: i32,
        sources: &StructStarSources,
        item_columns: &[ItemColumn],
        source_references: &mut IndexMap<String, SourceReference>,
        struct_projections: &mut IndexMap<String, StructProjection>,
    ) -> Res<Vec<Tok>> {
        self.struct_star_replacement_range(
            open + 1,
            close,
            target_start,
            target_dot,
            sources,
            item_columns,
            source_references,
            struct_projections,
            false,
        )
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn struct_star_replacement_range(
        &mut self,
        start: i32,
        close: i32,
        target_start: i32,
        target_dot: i32,
        sources: &StructStarSources,
        item_columns: &[ItemColumn],
        source_references: &mut IndexMap<String, SourceReference>,
        struct_projections: &mut IndexMap<String, StructProjection>,
        nested: bool,
    ) -> Res<Vec<Tok>> {
        let target = self.significant_2(target_start, target_dot);
        let mut body = Vec::new();
        let target_in_scope = self.target_path_in_scope(target_start, target_dot, sources, nested);
        let mut i = start - 1;
        loop {
            i += 1;
            if i >= close {
                break;
            }
            let target_end = if target_in_scope {
                self.match_path(i, close, &target)
            } else {
                -1
            };
            if target_end >= 0 {
                let dot = self.next_significant(target_end, close);
                let field = if dot < 0 {
                    -1
                } else {
                    self.next_significant(dot + 1, close)
                };
                if dot >= 0
                    && self.tokens[dot as usize].is_punct(".")
                    && field >= 0
                    && is_name(&self.tokens[field as usize])
                {
                    let whole =
                        self.whole_struct_reference(target_start, target_dot, struct_projections);
                    body.push(Token::raw(format!(
                        "{}.{}",
                        quote_ident(&whole),
                        quote_ident(self.tokens[field as usize].identifier_text())
                    )));
                    i = field;
                    continue;
                }
                let whole =
                    self.whole_struct_reference(target_start, target_dot, struct_projections);
                body.push(Token::raw(quote_ident(&whole)));
                i = target_end - 1;
                continue;
            }
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(") {
                let nested_end = self.nested_query_close(i, close)?;
                if nested_end >= 0 {
                    body.push(token);
                    let shadowed = self.nested_aliases(i + 1, nested_end)?;
                    let inner = sources.without(&shadowed);
                    body.extend(self.struct_star_replacement_range(
                        i + 1,
                        nested_end,
                        target_start,
                        target_dot,
                        &inner,
                        item_columns,
                        source_references,
                        struct_projections,
                        true,
                    )?);
                    body.push(self.tokens[nested_end as usize].clone());
                    i = nested_end;
                    continue;
                }
            }
            let previous = self.significant_before(i);
            let names_replacement =
                previous >= 0 && self.tokens[previous as usize].is_keyword("AS");
            if is_name(&token) && !self.is_preceded_by_dot(i) && !names_replacement {
                let qualifier = token.identifier_text().to_string();
                let lower = qualifier.to_lowercase();
                let dot = self.next_significant(i + 1, close);
                let column = if dot < 0 {
                    -1
                } else {
                    self.next_significant(dot + 1, close)
                };
                let qualified = dot >= 0
                    && self.tokens[dot as usize].is_punct(".")
                    && column >= 0
                    && is_name(&self.tokens[column as usize])
                    && sources.aliases.contains(&lower)
                    && !sources.range_variables.contains(&lower);
                if qualified {
                    let column_name = self.tokens[column as usize].identifier_text().to_string();
                    let path = self.projected_path(
                        &qualifier,
                        &column_name,
                        column,
                        close,
                        sources,
                        item_columns,
                        source_references,
                    )?;
                    body.push(Token::raw(path));
                    i = self.path_end(column, close);
                    continue;
                }
                let after = self.next_significant(i + 1, close);
                let call = after >= 0 && self.tokens[after as usize].is_punct("(");
                if !nested && !call && !self.in_syntax_role(i, close) {
                    if let Some(reference) =
                        self.bare_source_reference(sources, &qualifier, source_references)
                    {
                        let tail = self.path_tail(after, close);
                        body.push(Token::raw(quote_ident(&reference) + &tail.text));
                        i = if tail.last_index < 0 {
                            i
                        } else {
                            tail.last_index
                        };
                        continue;
                    }
                    if let Some(row_value) =
                        self.from_row_value(i, close, sources, struct_projections)
                    {
                        body.push(Token::raw(row_value.text));
                        i = row_value.last_index;
                        continue;
                    }
                    if sources.all_known && !STRUCT_STAR_SYNTAX_WORDS.contains(&token.upper()) {
                        return Err(invalid_query(format!("Unrecognized name: {qualifier}")));
                    }
                }
            }
            body.push(token);
        }
        Ok(body)
    }

    pub(crate) fn from_row_value(
        &mut self,
        index: i32,
        end: i32,
        sources: &StructStarSources,
        projections: &mut IndexMap<String, StructProjection>,
    ) -> Option<PathTail> {
        let token = self.tokens[index as usize].clone();
        let source_alias = sources
            .aliases
            .contains(&token.identifier_text().to_lowercase());
        if !source_alias
            && (sources.all_known
                || token.kind != Kind::Qident && STRUCT_STAR_SYNTAX_WORDS.contains(&token.upper()))
        {
            return None;
        }
        let dot = self.next_significant(index + 1, end);
        let tail = self.path_tail(dot, end);
        let last = if tail.last_index < 0 {
            index
        } else {
            tail.last_index
        };
        let after = self.next_significant(last + 1, end);
        if after >= 0 && self.tokens[after as usize].is_punct("(") {
            return None;
        }
        let alias = self.projection_for(&[token], projections);
        Some(PathTail {
            text: quote_ident(&alias) + &tail.text,
            last_index: last,
        })
    }

    pub(crate) fn path_tail(&mut self, dot: i32, end: i32) -> PathTail {
        if dot < 0 || !self.tokens[dot as usize].is_punct(".") {
            return PathTail {
                text: String::new(),
                last_index: -1,
            };
        }
        let mut text = String::new();
        let mut field = self.next_significant(dot + 1, end);
        let mut last = -1;
        while field >= 0 && is_name(&self.tokens[field as usize]) {
            text.push('.');
            text.push_str(&quote_ident(self.tokens[field as usize].identifier_text()));
            last = field;
            let next_dot = self.next_significant(field + 1, end);
            if next_dot < 0 || !self.tokens[next_dot as usize].is_punct(".") {
                break;
            }
            field = self.next_significant(next_dot + 1, end);
        }
        PathTail {
            text,
            last_index: last,
        }
    }

    pub(crate) fn in_syntax_role(&mut self, index: i32, end: i32) -> bool {
        let token = self.tokens[index as usize].clone();
        if token.kind == Kind::Qident || !STRUCT_STAR_SYNTAX_WORDS.contains(&token.upper()) {
            return false;
        }
        if self.is_interval_part_syntax(index) || self.is_date_part_syntax(index, end) {
            return true;
        }
        let previous = self.significant_before(index);
        if previous < 0 {
            return false;
        }
        let before = &self.tokens[previous as usize];
        before.kind == Kind::Number
            || before.kind == Kind::String
            || before.is_keyword("INTERVAL")
            || before.is_keyword("TO")
    }

    pub(crate) fn operand_fields(
        &mut self,
        select: i32,
        start: i32,
        end: i32,
    ) -> Res<Option<IndexSet<String>>> {
        if let Some(literal) = self.struct_literal_fields_2(start, end)? {
            return Ok(Some(literal));
        }
        let tokens_in_operand = self.significant_2(start, end);
        let mut i = tokens_in_operand.len() as i32;
        loop {
            i -= 1;
            if i < 0 {
                break;
            }
            if !is_name(&tokens_in_operand[i as usize]) {
                continue;
            }
            let mut first = i;
            while first >= 2
                && tokens_in_operand[(first - 1) as usize].is_punct(".")
                && is_name(&tokens_in_operand[(first - 2) as usize])
            {
                first -= 2;
            }
            let mut path = Vec::new();
            let mut part = first;
            while part <= i {
                path.extend(path_segments(&tokens_in_operand[part as usize]));
                part += 2;
            }
            if let Some(fields) = self.column_fields(select, &path)? {
                return Ok(Some(fields));
            }
            i = first;
        }
        Ok(None)
    }

    pub(crate) fn bare_star_field(
        &mut self,
        index: i32,
        end: i32,
        fields: &IndexSet<String>,
        reserved: &IndexSet<String>,
    ) -> Res<Option<String>> {
        let token = self.tokens[index as usize].clone();
        if (token.kind != Kind::Ident && token.kind != Kind::Qident)
            || self.is_preceded_by_dot(index)
        {
            return Ok(None);
        }
        let name = token.identifier_text().to_lowercase();
        let previous = self.significant_before(index);
        if reserved.contains(&name)
            || previous >= 0 && self.tokens[previous as usize].is_keyword("AS")
        {
            return Ok(None);
        }
        let next = self.next_significant(index + 1, end);
        if next >= 0 {
            let n = &self.tokens[next as usize];
            if n.is_punct("(")
                || n.is_punct(".")
                || n.kind == Kind::String
                || n.kind == Kind::Number
            {
                return Ok(None);
            }
        }
        if !fields.is_empty() {
            return Ok(if fields.contains(&name) {
                Some(name)
            } else {
                None
            });
        }
        Ok(if self.bare_outer_name(index, end, false)? {
            Some(name)
        } else {
            None
        })
    }

    pub(crate) fn bare_outer_name(
        &mut self,
        index: i32,
        end: i32,
        inside_aggregate_names: bool,
    ) -> Res<bool> {
        let token = self.tokens[index as usize].clone();
        if (token.kind != Kind::Ident && token.kind != Kind::Qident)
            || self.is_preceded_by_dot(index)
        {
            return Ok(false);
        }
        let previous = self.significant_before(index);
        if previous >= 0 && self.tokens[previous as usize].is_keyword("AS") {
            return Ok(false);
        }
        let next = self.next_significant(index + 1, end);
        if next >= 0 {
            let n = &self.tokens[next as usize];
            if n.is_punct("(")
                || n.is_punct(".")
                || n.kind == Kind::String
                || n.kind == Kind::Number
            {
                return Ok(false);
            }
        }
        let upper = token.upper();
        if GOOGLESQL_RESERVED.contains(upper.as_str())
            || DATE_PART_NAMES.contains(upper.as_str())
            || STRUCT_STAR_CLAUSES.contains(upper.as_str())
            || STRUCT_STAR_SYNTAX_WORDS.contains(upper.as_str())
            || WINDOW_TAIL_WORDS.contains(upper.as_str())
            || STRUCT_STAR_WRAPPER_TYPES.contains(upper.as_str())
            || PARENLESS_FUNCTIONS.contains(upper.as_str())
            || self.in_syntax_role(index, end)
        {
            return Ok(false);
        }
        Ok(inside_aggregate_names || !self.inside_aggregate_argument(index)?)
    }

    pub(crate) fn inside_aggregate_argument(&mut self, index: i32) -> Res<bool> {
        let mut depth = 0;
        let mut i = index - 1;
        while i >= 0 {
            let token = self.tokens[i as usize].clone();
            i -= 1;
            if token.is_punct(")") {
                depth += 1;
                continue;
            }
            if !token.is_punct("(") {
                continue;
            }
            if depth > 0 {
                depth -= 1;
                continue;
            }
            let open = i + 1;
            let call = self.significant_before(open);
            if call < 0 || self.tokens[call as usize].kind != Kind::Ident {
                return Ok(false);
            }
            if self.tokens[call as usize].upper() == "OVER" {
                return Ok(false);
            }
            let close = self.matching_paren(open)?;
            let after = if close < 0 {
                -1
            } else {
                self.next_significant(close + 1, self.tokens.len() as i32)
            };
            return Ok(self.is_aggregate_call_name(call)
                && (after < 0 || !self.tokens[after as usize].is_keyword("OVER")));
        }
        Ok(false)
    }

    pub(crate) fn rewrite_star_field_references(
        &mut self,
        start: i32,
        end: i32,
        star_alias: &str,
        fields: &IndexSet<String>,
        reserved: &IndexSet<String>,
    ) -> Res<Vec<Tok>> {
        let mut out = Vec::new();
        let mut i = start - 1;
        loop {
            i += 1;
            if i >= end {
                break;
            }
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(") {
                let nested_end = self.nested_query_close(i, end)?;
                if nested_end >= 0 {
                    out.extend_from_slice(&self.tokens[i as usize..(nested_end + 1) as usize]);
                    i = nested_end;
                    continue;
                }
            }
            if self.bare_star_field(i, end, fields, reserved)?.is_none() {
                out.push(token);
                continue;
            }
            out.push(Token::raw(format!(
                "struct_extract({star_alias}, '{}')",
                token.identifier_text().replace('\'', "''")
            )));
        }
        Ok(out)
    }

    pub(crate) fn path_end(&mut self, column: i32, end: i32) -> i32 {
        let mut position = column;
        loop {
            let dot = self.next_significant(position + 1, end);
            let next = if dot < 0 {
                -1
            } else {
                self.next_significant(dot + 1, end)
            };
            if dot < 0
                || !self.tokens[dot as usize].is_punct(".")
                || next < 0
                || !is_name(&self.tokens[next as usize])
            {
                return position;
            }
            position = next;
        }
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn projected_path(
        &mut self,
        qualifier: &str,
        column: &str,
        column_index: i32,
        end: i32,
        sources: &StructStarSources,
        item_columns: &[ItemColumn],
        source_references: &mut IndexMap<String, SourceReference>,
    ) -> Res<String> {
        let reference = self.source_column_reference(
            qualifier,
            column,
            sources,
            item_columns,
            source_references,
        )?;
        let mut path = quote_ident(&reference);
        let mut position = column_index;
        loop {
            let dot = self.next_significant(position + 1, end);
            let next = if dot < 0 {
                -1
            } else {
                self.next_significant(dot + 1, end)
            };
            if dot < 0
                || !self.tokens[dot as usize].is_punct(".")
                || next < 0
                || !is_name(&self.tokens[next as usize])
            {
                return Ok(path);
            }
            path.push('.');
            path.push_str(&quote_ident(self.tokens[next as usize].identifier_text()));
            position = next;
        }
    }

    pub(crate) fn source_column_reference(
        &mut self,
        qualifier: &str,
        column: &str,
        sources: &StructStarSources,
        item_columns: &[ItemColumn],
        source_references: &mut IndexMap<String, SourceReference>,
    ) -> Res<String> {
        let selected = selected_column(item_columns, qualifier, column);
        let columns = sources.columns_by_alias.get(&qualifier.to_lowercase());
        if columns.is_none_or(|c| c.contains(&column.to_lowercase())) {
            return Ok(match selected {
                Some(selected) => selected,
                None => self.source_reference(qualifier, column, source_references),
            });
        }
        if sources.all_known {
            return Err(invalid_query(format!(
                "Unrecognized name: {qualifier}.{column}"
            )));
        }
        Ok(self.source_reference(qualifier, column, source_references))
    }

    pub(crate) fn target_path_in_scope(
        &mut self,
        target_start: i32,
        target_dot: i32,
        sources: &StructStarSources,
        nested: bool,
    ) -> bool {
        if !nested {
            return true;
        }
        let path = self.significant_2(target_start, target_dot);
        if path.len() < 3 || !is_name(&path[0]) || !path[1].is_punct(".") {
            return false;
        }
        sources
            .aliases
            .contains(&path[0].identifier_text().to_lowercase())
    }

    pub(crate) fn struct_star_sources(
        &mut self,
        tail_start: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<StructStarSources> {
        let mut from = -1;
        for i in tail_start..end {
            if self.parenthesis_depth(i)? == query_depth && self.is_from_clause(i) {
                from = i;
                break;
            }
        }
        if from < 0 {
            return Ok(StructStarSources {
                columns_by_alias: IndexMap::new(),
                aliases: IndexSet::new(),
                range_variables: IndexSet::new(),
                using_sources: IndexMap::new(),
                all_known: false,
            });
        }
        let source_list = self.projection_sources(from, query_depth)?;
        let mut columns_by_alias = IndexMap::new();
        let mut aliases = IndexSet::new();
        let mut range_variables = IndexSet::new();
        let mut all_known = true;
        for source in &source_list {
            let Some(alias) = &source.alias else {
                all_known = false;
                continue;
            };
            let alias = alias.to_lowercase();
            aliases.insert(alias.clone());
            if self.tokens[source.start_token as usize].is_keyword("UNNEST") {
                range_variables.insert(alias.clone());
            }
            let Some(columns) = self.source_columns(source)? else {
                all_known = false;
                continue;
            };
            columns_by_alias.insert(alias, columns);
        }
        let mut using_sources: IndexMap<String, Vec<String>> = IndexMap::new();
        for index in 1..source_list.len() {
            let joined = &source_list[index];
            for column in self.using_columns_after_source(joined, query_depth)? {
                let key = column.to_lowercase();
                let mut participants = using_sources.get(&key).cloned().unwrap_or_default();
                if participants.is_empty() {
                    for source in &source_list[..index] {
                        if let Some(alias) = &source.alias
                            && self.source_exposes_column(source, &column)? {
                                participants.push(alias.to_lowercase());
                            }
                    }
                }
                if let Some(alias) = &joined.alias {
                    let alias = alias.to_lowercase();
                    if !participants.contains(&alias) {
                        participants.push(alias);
                    }
                }
                using_sources.insert(key, participants);
            }
        }
        Ok(StructStarSources {
            columns_by_alias,
            aliases,
            range_variables,
            using_sources,
            all_known,
        })
    }

    pub(crate) fn aggregate_call_open(&mut self, start: i32, end: i32) -> i32 {
        if start < 0
            || start as usize >= self.tokens.len()
            || self.tokens[start as usize].kind != Kind::Ident
        {
            return -1;
        }
        let name = self.tokens[start as usize].upper();
        let mut function = start;
        if name == "HLL_COUNT" {
            let dot = self.next_significant(start + 1, end);
            if dot < 0 || !self.tokens[dot as usize].is_punct(".") {
                return -1;
            }
            function = self.next_significant(dot + 1, end);
            if function < 0
                || function as usize >= self.tokens.len()
                || !HLL_COUNT_AGGREGATES.contains(self.tokens[function as usize].upper().as_str())
            {
                return -1;
            }
        } else if !STRUCT_STAR_AGGREGATES.contains(name.as_str()) {
            return -1;
        }
        let open = self.next_significant(function + 1, end);
        if open >= 0 && open < end && self.tokens[open as usize].is_punct("(") {
            open
        } else {
            -1
        }
    }

    pub(crate) fn is_aggregate_call_name(&mut self, function: i32) -> bool {
        if function < 0 || function as usize >= self.tokens.len() {
            return false;
        }
        let name = self.tokens[function as usize].upper();
        if STRUCT_STAR_AGGREGATES.contains(name.as_str()) {
            return true;
        }
        if !HLL_COUNT_AGGREGATES.contains(name.as_str()) {
            return false;
        }
        let dot = self.significant_before(function);
        if dot < 0 || !self.tokens[dot as usize].is_punct(".") {
            return false;
        }
        let qualifier = self.significant_before(dot);
        qualifier >= 0 && self.tokens[qualifier as usize].upper() == "HLL_COUNT"
    }

    pub(crate) fn validate_aggregate_star_operand(
        &mut self,
        select: i32,
        start: i32,
        end: i32,
    ) -> Res<()> {
        let first_token = self.next_non_space(start, end);
        let after_open = if first_token >= 0 && self.tokens[first_token as usize].is_punct("(") {
            self.next_non_space(first_token + 1, end)
        } else {
            -1
        };
        if after_open >= 0
            && self.tokens[after_open as usize].kind == Kind::Raw
            && self.tokens[after_open as usize]
                .text
                .contains(INDEXED_AGGREGATE_PREFIX)
        {
            return Ok(());
        }
        let operand = self.unwrapped_operand(start, end)?;
        let first = self.next_significant(operand[0], operand[1]);
        if first < 0 {
            return Ok(());
        }
        let token = self.tokens[first as usize].clone();
        if token.kind != Kind::Ident || token.is_keyword("ANY_VALUE") {
            return Ok(());
        }
        let open = self.aggregate_call_open(first, operand[1]);
        if open < 0 {
            return Ok(());
        }
        if token.upper() == "HLL_COUNT" {
            let hll_dot = self.next_significant(first + 1, operand[1]);
            let counter = if hll_dot < 0 {
                -1
            } else {
                self.next_significant(hll_dot + 1, operand[1])
            };
            let type_name = if counter >= 0 && self.tokens[counter as usize].upper() == "MERGE" {
                "INT64"
            } else {
                "BYTES"
            };
            return Err(invalid_query(format!(
                "Dot-star is not supported for type {type_name}"
            )));
        }
        let close = self.matching_paren(open)?;
        let after_call = if close < 0 {
            -1
        } else {
            self.next_non_space(close + 1, operand[1])
        };
        let name = token.upper();
        if after_call >= 0
            && (self.tokens[after_call as usize].is_punct("[")
                || self.tokens[after_call as usize].kind == Kind::Raw)
            && (name == "ARRAY_AGG" || name == "ARRAY_CONCAT_AGG")
        {
            return Ok(());
        }
        if name == "COUNT" || name == "COUNTIF" {
            return Err(invalid_query("Dot-star is not supported for type INT64"));
        }
        if name == "ARRAY_AGG" || name == "ARRAY_CONCAT_AGG" {
            return Err(invalid_query("Dot-star is not supported for type ARRAY"));
        }
        if self.operand_fields(select, open + 1, close)?.is_some() {
            return Err(invalid_query(format!(
                "{name} is not defined for arguments of type STRUCT"
            )));
        }
        Err(invalid_query(
            "Dot-star is not supported for the aggregate expression",
        ))
    }

    pub(crate) fn unwrapped_operand(&mut self, start: i32, end: i32) -> Res<Vec<i32>> {
        let mut end = end;
        let mut first = self.next_significant(start, end);
        let mut last = self.previous_significant(end - 1);
        while first >= 0 && last >= 0 && self.tokens[first as usize].is_punct("(") {
            let close = self.matching_paren(first)?;
            if close < 0 || self.previous_significant(end - 1) != close {
                break;
            }
            let next = self.next_significant(first + 1, close);
            let inner_last = self.previous_significant(close - 1);
            if next < 0 || inner_last < 0 {
                break;
            }
            first = next;
            last = inner_last;
            end = close;
        }
        Ok(vec![first, self.previous_significant(last) + 1])
    }

    pub(crate) fn is_query_operand(&mut self, start: i32, end: i32) -> Res<bool> {
        let first = self.next_significant(start, end);
        Ok(first >= 0
            && self.tokens[first as usize].is_punct("(")
            && self.nested_query_close(first, end)? >= 0)
    }

    pub(crate) fn all_siblings_aggregate(
        &mut self,
        items: &[Vec<i32>],
        target_item: i32,
    ) -> Res<bool> {
        for (index, item) in items.iter().enumerate() {
            if index as i32 == target_item {
                continue;
            }
            let first = self.next_significant(item[0], item[1]);
            let as_ = self.top_level_as(item[0], item[1]);
            let alias = if as_ >= 0 {
                as_
            } else {
                self.implicit_select_alias(item[0], item[1])
            };
            let expression_end = if alias >= 0 { alias } else { item[1] };
            if !self.struct_star_aggregates(first, expression_end)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(crate) fn struct_star_aggregates(&mut self, start: i32, end: i32) -> Res<bool> {
        for i in start..end {
            if self.tokens[i as usize].kind != Kind::Ident
                || self.is_preceded_by_dot(i)
                || self.inside_nested_query(i, start)
            {
                continue;
            }
            let next = self.aggregate_call_open(i, end);
            if next >= 0 {
                let close = self.matching_paren(next)?;
                let after = if close < 0 {
                    -1
                } else {
                    self.next_significant(close + 1, end)
                };
                if after < 0 || !self.tokens[after as usize].is_keyword("OVER") {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(crate) fn has_window_expression(&mut self, start: i32, end: i32) -> Res<bool> {
        let nested = self.nested_query_positions(start, end)?;
        for i in start..end {
            if !nested[i as usize] && self.tokens[i as usize].is_keyword("OVER") {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn inside_nested_query(&mut self, index: i32, select: i32) -> bool {
        let mut position = index;
        loop {
            let open = self.enclosing_parenthesis(position);
            if open < 0 || open < select {
                return false;
            }
            let next = self.next_non_space(open + 1, self.tokens.len() as i32);
            if next >= 0 && starts_query(&self.tokens[next as usize]) {
                return true;
            }
            position = open;
        }
    }

    pub(crate) fn nested_aliases(&mut self, start: i32, end: i32) -> Res<IndexSet<String>> {
        let depth = self.parenthesis_depth(start)?;
        let mut select = -1;
        for i in start..end {
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_keyword("SELECT") {
                select = i;
                break;
            }
        }
        if select < 0 {
            return Ok(IndexSet::new());
        }
        let mut names = IndexSet::new();
        for i in select + 1..end {
            if self.parenthesis_depth(i)? == depth && self.is_from_clause(i) {
                for source in self.projection_sources(i, depth)? {
                    if let Some(alias) = &source.alias {
                        names.insert(alias.to_lowercase());
                    }
                }
                break;
            }
        }
        Ok(names)
    }

    pub(crate) fn source_columns(
        &mut self,
        source: &ProjectionSource,
    ) -> Res<Option<IndexSet<String>>> {
        if source.direct_table {
            let columns = match self.projection_source_table(source.start_token)? {
                Some(table) => (self.columns_of)(&table),
                None => None,
            };
            return Ok(columns.map(|c| lowercased_names(&c)));
        }
        let name = self.tokens[source.start_token as usize].clone();
        if is_name(&name)
            && let Some(cte) = self.cte_columns(name.identifier_text(), source.start_token)? {
                return Ok(Some(cte));
            }
        let inner = self.next_significant(source.start_token + 1, self.tokens.len() as i32);
        if inner < 0 || !self.tokens[inner as usize].is_keyword("SELECT") {
            return Ok(None);
        }
        self.select_list_columns(inner)
    }

    pub(crate) fn select_list_columns(&mut self, select: i32) -> Res<Option<IndexSet<String>>> {
        let Some(items) = self.select_items(select) else {
            return Ok(None);
        };
        let mut names = IndexSet::new();
        for item in &items {
            if self.expands_star(item) {
                let Some(expanded) = self.struct_star_columns(select, item[0], item[1])? else {
                    return Ok(None);
                };
                names.extend(expanded);
                continue;
            }
            let Some(name) = self.output_name_text(item[0], item[1]) else {
                return Ok(None);
            };
            names.insert(name.to_lowercase());
        }
        Ok(Some(names))
    }

    pub(crate) fn struct_star_columns(
        &mut self,
        select: i32,
        start: i32,
        end: i32,
    ) -> Res<Option<IndexSet<String>>> {
        let item = self.significant_2(start, end);
        if item.is_empty() {
            return Ok(None);
        }
        if item[0].is_punct("*") {
            let columns = self.star_columns(select)?;
            return Ok(self.without_excluded_columns(columns.as_ref(), &item));
        }
        let mut star = 0;
        while star < item.len() && !item[star].is_punct("*") {
            star += 1;
        }
        let dot = star as i32 - 1;
        if dot < 1 || !item[dot as usize].is_punct(".") || !is_name(&item[(dot - 1) as usize]) {
            return Ok(None);
        }
        let mut path = Vec::new();
        for i in 0..dot as usize {
            if i % 2 == 0 {
                if !is_name(&item[i]) {
                    return Ok(None);
                }
                path.extend(path_segments(&item[i]));
            } else if !item[i].is_punct(".") {
                return Ok(None);
            }
        }
        let columns = self.column_fields(select, &path)?;
        Ok(self.without_excluded_columns(columns.as_ref(), &item))
    }

    pub(crate) fn without_excluded_columns(
        &mut self,
        columns: Option<&IndexSet<String>>,
        item: &[Tok],
    ) -> Option<IndexSet<String>> {
        let columns = columns?;
        let mut excluded = IndexSet::new();
        for i in 0..item.len() {
            if !item[i].is_keyword("EXCEPT") || i + 1 >= item.len() || !item[i + 1].is_punct("(") {
                continue;
            }
            let mut depth = 0;
            for token in &item[i + 1..] {
                if token.is_punct("(") {
                    depth += 1;
                    continue;
                }
                if token.is_punct(")") {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                if is_name(token) {
                    excluded.insert(token.identifier_text().to_lowercase());
                }
            }
            break;
        }
        if excluded.is_empty() {
            return Some(columns.clone());
        }
        Some(
            columns
                .iter()
                .filter(|c| !excluded.contains(*c))
                .cloned()
                .collect(),
        )
    }

    pub(crate) fn column_fields(
        &mut self,
        select: i32,
        path: &[String],
    ) -> Res<Option<IndexSet<String>>> {
        let depth = self.parenthesis_depth(select)?;
        for i in select + 1..self.tokens.len() as i32 {
            if self.parenthesis_depth(i)? < depth {
                break;
            }
            if self.parenthesis_depth(i)? != depth || !self.is_from_clause(i) {
                continue;
            }
            let sources = self.projection_sources(i, depth)?;
            let qualified = path.len() > 1
                && sources.iter().any(|s| {
                    s.alias
                        .as_deref()
                        .is_some_and(|a| equals_ignore_case(a, &path[0]))
                });
            let column_path = if qualified { &path[1..] } else { path };
            for source in &sources {
                if qualified
                    && !source
                        .alias
                        .as_deref()
                        .is_some_and(|a| equals_ignore_case(a, &path[0]))
                {
                    continue;
                }
                if source.direct_table {
                    let mut fields = match self.projection_source_table(source.start_token)? {
                        Some(table) => (self.fields_of)(&table),
                        None => None,
                    };
                    for segment in column_path {
                        let Some(current) = &fields else {
                            break;
                        };
                        let matching = current
                            .iter()
                            .find(|f| {
                                equals_ignore_case(f.name.as_deref().expect("field name"), segment)
                            })
                            .cloned();
                        fields = matching.and_then(|m| m.fields);
                    }
                    if let Some(fields) = fields {
                        return Ok(Some(
                            fields
                                .iter()
                                .map(|f| f.name.as_deref().expect("field name").to_lowercase())
                                .collect(),
                        ));
                    }
                    continue;
                }
                let source_select = self.source_select(source)?;
                if source_select < 0 {
                    continue;
                }
                let Some(expression) = self.item_expression(source_select, &column_path[0]) else {
                    continue;
                };
                if let Some(fields) =
                    self.struct_literal_fields_3(expression[0], expression[1], &column_path[1..])?
                {
                    return Ok(Some(fields));
                }
            }
            break;
        }
        Ok(None)
    }

    pub(crate) fn source_select(&mut self, source: &ProjectionSource) -> Res<i32> {
        if source.direct_table {
            return Ok(-1);
        }
        let inner = self.next_significant(source.start_token + 1, self.tokens.len() as i32);
        if inner >= 0 && self.tokens[inner as usize].is_keyword("SELECT") {
            return Ok(inner);
        }
        let name = self.tokens[source.start_token as usize].clone();
        if is_name(&name) {
            self.cte_select(name.identifier_text(), source.start_token)
        } else {
            Ok(-1)
        }
    }

    pub(crate) fn item_expression(&mut self, select: i32, name: &str) -> Option<Vec<i32>> {
        let items = self.select_items(select)?;
        for item in items {
            let output_name = self.output_name_text(item[0], item[1]);
            if output_name.is_some_and(|o| equals_ignore_case(&o, name)) {
                return Some(item);
            }
        }
        None
    }

    pub(crate) fn struct_literal_fields_2(
        &mut self,
        start: i32,
        end: i32,
    ) -> Res<Option<IndexSet<String>>> {
        self.struct_literal_fields_3(start, end, &[])
    }

    pub(crate) fn struct_literal_fields_3(
        &mut self,
        start: i32,
        end: i32,
        nested_path: &[String],
    ) -> Res<Option<IndexSet<String>>> {
        let first = self.next_significant(start, end);
        if first < 0 || !self.tokens[first as usize].is_keyword("STRUCT") {
            return Ok(None);
        }
        let open = self.next_significant(first + 1, end);
        if open < 0 || !self.tokens[open as usize].is_punct("(") {
            return Ok(None);
        }
        let close = self.matching_paren(open)?;
        if close < 0 || close >= end {
            return Ok(None);
        }
        let fields = self.google_sql_struct_fields(open, close)?;
        if !nested_path.is_empty() {
            let Some(expression) = fields.get(&nested_path[0].to_lowercase()) else {
                return Ok(None);
            };
            let (Some(head), Some(tail)) = (expression.first(), expression.last()) else {
                return Ok(None);
            };
            let from = token_index(&self.tokens, head);
            let to = token_index(&self.tokens, tail) + 1;
            return self.struct_literal_fields_3(from, to, &nested_path[1..]);
        }
        Ok(Some(fields.keys().cloned().collect()))
    }

    pub(crate) fn star_columns(&mut self, select: i32) -> Res<Option<IndexSet<String>>> {
        if !self.struct_star_column_scopes.insert(select) {
            return Ok(None);
        }
        let result = (|| -> Res<Option<IndexSet<String>>> {
            let depth = self.parenthesis_depth(select)?;
            for i in select + 1..self.tokens.len() as i32 {
                if self.parenthesis_depth(i)? < depth {
                    break;
                }
                if self.parenthesis_depth(i)? == depth && self.is_from_clause(i) {
                    let sources = self.projection_sources(i, depth)?;
                    return if sources.len() == 1 {
                        self.source_columns(&sources[0])
                    } else {
                        Ok(None)
                    };
                }
            }
            Ok(None)
        })();
        self.struct_star_column_scopes.shift_remove(&select);
        result
    }

    pub(crate) fn cte_columns(
        &mut self,
        name: &str,
        position: i32,
    ) -> Res<Option<IndexSet<String>>> {
        let mut nearest: Option<CteScope> = None;
        let mut nearest_start = -1;
        for scope in &self.cte_scopes {
            if !equals_ignore_case(&scope.name, name) {
                continue;
            }
            let with = token_index(&self.tokens, &scope.start);
            let scope_end = scope.end.as_ref().map_or(self.tokens.len() as i32, |e| token_index(&self.tokens, e));
            if with < 0 || with >= position || position >= scope_end || with < nearest_start {
                continue;
            }
            nearest = Some(scope.clone());
            nearest_start = with;
        }
        if nearest.is_none() {
            return Ok(None);
        }
        let select = self.cte_select(name, position)?;
        if select < 0 {
            Ok(None)
        } else {
            self.select_list_columns(select)
        }
    }

    pub(crate) fn cte_select(&mut self, name: &str, position: i32) -> Res<i32> {
        let mut nearest: Option<CteScope> = None;
        let mut nearest_start = -1;
        for scope in &self.cte_scopes {
            if !equals_ignore_case(&scope.name, name) {
                continue;
            }
            let with = token_index(&self.tokens, &scope.start);
            let scope_end = scope.end.as_ref().map_or(self.tokens.len() as i32, |e| token_index(&self.tokens, e));
            if with < 0 || with >= position || position >= scope_end || with < nearest_start {
                continue;
            }
            nearest = Some(scope.clone());
            nearest_start = with;
        }
        let Some(nearest) = nearest else {
            return Ok(-1);
        };
        let scope_end = nearest.end.as_ref().map_or(self.tokens.len() as i32, |e| token_index(&self.tokens, e));
        for i in nearest_start + 1..scope_end {
            if !is_name(&self.tokens[i as usize])
                || !equals_ignore_case(self.tokens[i as usize].identifier_text(), name)
            {
                continue;
            }
            let as_ = self.next_significant(i + 1, scope_end);
            let open = if as_ < 0 {
                -1
            } else {
                self.next_significant(as_ + 1, scope_end)
            };
            if as_ >= 0
                && self.tokens[as_ as usize].is_keyword("AS")
                && open >= 0
                && self.tokens[open as usize].is_punct("(")
            {
                let close = self.matching_paren(open)?;
                let select = self.next_significant(open + 1, close);
                if select >= 0 && self.tokens[select as usize].is_keyword("SELECT") {
                    return Ok(select);
                }
            }
        }
        Ok(-1)
    }

    pub(crate) fn with_big_query_output_names(
        &mut self,
        select: &[Tok],
        written: Option<&[String]>,
        names: Option<&[String]>,
    ) -> Res<Vec<Tok>> {
        let (Some(written), Some(names)) = (written, names) else {
            return Ok(select.to_vec());
        };
        if names == duck_output_names(written).as_slice() {
            return Ok(select.to_vec());
        }
        let mut wrapped = Vec::new();
        wrapped.extend(Lexer::new("SELECT ").tokenize()?);
        for (index, name) in names.iter().enumerate() {
            if index > 0 {
                wrapped.extend(comma_separator());
            }
            wrapped.extend(positional_column(index as i32 + 1, name));
        }
        wrapped.extend(Lexer::new(" FROM (").tokenize()?);
        wrapped.extend_from_slice(select);
        let alias = self.struct_star_name("_floci_names");
        wrapped.extend(Lexer::new(&format!(") AS `{alias}`")).tokenize()?);
        Ok(wrapped)
    }

    pub(crate) fn pivot_shape(&mut self, select: i32) -> Res<Option<PivotShape>> {
        let depth = self.parenthesis_depth(select)?;
        let from = self.names_from_clause(select, depth)?;
        if from < 0 {
            return Ok(None);
        }
        let query_end = self.struct_star_query_end(select)?;
        let from_end = self.struct_star_from_end(from, query_end, depth)?;
        let mut pivot = -1;
        for i in from..from_end {
            if self.parenthesis_depth(i)? != depth {
                continue;
            }
            if self.tokens[i as usize].is_keyword("UNPIVOT") {
                return Ok(None);
            }
            if self.tokens[i as usize].is_keyword("PIVOT") {
                pivot = i;
                break;
            }
        }
        if pivot < 0 {
            return Ok(None);
        }
        let sources = self.projection_sources(from, depth)?;
        if sources.len() != 1 {
            return Ok(None);
        }
        let Some(base) = self.source_written_columns(&sources[0], select)? else {
            return Ok(None);
        };
        let mut open = -1;
        for i in pivot + 1..from_end {
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_punct("(") {
                open = i;
                break;
            }
        }
        if open < 0 {
            return Ok(None);
        }
        let close = self.matching_paren(open)?;
        let contents_depth = depth + 1;
        let for_keyword = self.keyword_at_depth(open + 1, close, contents_depth, "FOR")?;
        if for_keyword < 0 {
            return Ok(None);
        }
        let mut consumed = IndexSet::new();
        for i in open + 1..for_keyword {
            if !self.is_reference_name(i, for_keyword, &IndexSet::new()) {
                continue;
            }
            let next = self.next_significant(i + 1, for_keyword);
            if next >= 0 && self.tokens[next as usize].is_punct(".") {
                continue;
            }
            consumed.insert(self.tokens[i as usize].identifier_text().to_lowercase());
        }
        let column = self.next_significant(for_keyword + 1, close);
        if column >= 0 && is_name(&self.tokens[column as usize]) {
            consumed.insert(
                self.tokens[column as usize]
                    .identifier_text()
                    .to_lowercase(),
            );
        }
        let mut remaining = Vec::new();
        for field in &base {
            if !consumed.contains(&field.to_lowercase()) {
                remaining.push(field.clone());
            }
        }
        let in_keyword = self.keyword_at_depth(for_keyword + 1, close, contents_depth, "IN")?;
        let generated = if in_keyword < 0 {
            None
        } else {
            self.pivot_generated_names(open + 1, for_keyword, in_keyword, close)?
        };
        Ok(Some(PivotShape {
            remaining,
            generated,
        }))
    }

    pub(crate) fn pivot_generated_names(
        &mut self,
        aggregates_start: i32,
        for_index: i32,
        in_index: i32,
        close: i32,
    ) -> Res<Option<Vec<String>>> {
        let mut prefixes: Vec<Option<String>> = Vec::new();
        for range in self.argument_ranges(aggregates_start, for_index) {
            let as_ = self.top_level_as(range[0], range[1]);
            let alias = if as_ >= 0 {
                self.next_significant(as_ + 1, range[1])
            } else {
                self.implicit_select_alias(range[0], range[1])
            };
            prefixes.push(if alias < 0 {
                None
            } else {
                Some(self.tokens[alias as usize].identifier_text().to_string())
            });
        }
        let values_open = self.next_significant(in_index + 1, close);
        if values_open < 0 || !self.tokens[values_open as usize].is_punct("(") {
            return Ok(None);
        }
        let mut values = Vec::new();
        let values_close = self.matching_paren(values_open)?;
        for range in self.argument_ranges(values_open, values_close) {
            let as_ = self.top_level_as(range[0], range[1]);
            let alias = if as_ >= 0 {
                self.next_significant(as_ + 1, range[1])
            } else {
                self.implicit_select_alias(range[0], range[1])
            };
            if alias >= 0 {
                values.push(self.tokens[alias as usize].identifier_text().to_string());
                continue;
            }
            let value = self.significant_2(range[0], range[1]);
            if value.len() != 1 || value[0].kind != Kind::String && value[0].kind != Kind::Number {
                return Ok(None);
            }
            values.push(if value[0].kind == Kind::String {
                value[0].val().to_string()
            } else {
                value[0].text.clone()
            });
        }
        if prefixes.len() == 1 && prefixes[0].is_none() {
            return Ok(Some(values));
        }
        if prefixes.iter().any(Option::is_none) {
            return Ok(None);
        }
        let mut generated = Vec::new();
        for prefix in prefixes.iter().flatten() {
            for value in &values {
                generated.push(format!("{prefix}_{value}"));
            }
        }
        Ok(Some(generated))
    }

    pub(crate) fn pivot_output_names(&mut self, select: i32) -> Res<Option<Vec<String>>> {
        let Some(shape) = self.pivot_shape(select)? else {
            return Ok(None);
        };
        let Some(generated) = shape.generated else {
            return Ok(None);
        };
        let mut names = shape.remaining;
        names.extend(generated);
        Ok(Some(names))
    }

    pub(crate) fn augment_pivot_star_exclusions(&mut self) -> Res<()> {
        let mut select = self.tokens.len() as i32;
        loop {
            select -= 1;
            if select < 0 {
                break;
            }
            if !self.tokens[select as usize].is_keyword("SELECT") {
                continue;
            }
            let Some(pivot) = self.pivot_shape(select)? else {
                continue;
            };
            let remaining = pivot.remaining;
            let suffixed = big_query_output_names(&remaining);
            let duplicates = name_counts(&remaining).values().any(|&count| count > 1);
            let Some(items) = self.select_items(select) else {
                continue;
            };
            for item in items.iter().rev() {
                let star = self.projection_star_index(item);
                if star < 0 {
                    continue;
                }
                let clause = self.next_significant(star + 1, item[1]);
                if clause < 0 || !self.tokens[clause as usize].is_keyword("EXCEPT") {
                    continue;
                }
                let open = self.next_significant(clause + 1, item[1]);
                if open < 0 || !self.tokens[open as usize].is_punct("(") {
                    continue;
                }
                let close = self.matching_paren(open)?;
                let mut extras: Vec<String> = Vec::new();
                for token in self.significant_2(open + 1, close) {
                    if token.kind != Kind::Ident && token.kind != Kind::Qident {
                        continue;
                    }
                    let name = token.identifier_text();
                    let written = remaining
                        .iter()
                        .any(|field| equals_ignore_case(field, name));
                    let generated =
                        !written && suffixed.iter().any(|n| equals_ignore_case(n, name));
                    if generated {
                        return Err(invalid_query(format!(
                            "Column {name} in SELECT * EXCEPT list does not exist"
                        )));
                    }
                    if !duplicates || !written {
                        continue;
                    }
                    for position in 0..remaining.len() {
                        if equals_ignore_case(&remaining[position], name)
                            && !equals_ignore_case(&suffixed[position], name)
                        {
                            extras.push(suffixed[position].clone());
                        }
                    }
                }
                if !extras.is_empty() {
                    let mut addition = Vec::new();
                    let distinct: IndexSet<String> = extras.into_iter().collect();
                    for extra in &distinct {
                        addition.extend(comma_separator());
                        addition.push(Token::new(
                            Kind::Qident,
                            quote_ident(extra),
                            Some(extra.clone()),
                        ));
                    }
                    self.tokens.splice(close as usize..close as usize, addition);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn unpivot_star_columns(&mut self, select: i32) -> Res<Option<Vec<StarColumn>>> {
        let depth = self.parenthesis_depth(select)?;
        let from = self.names_from_clause(select, depth)?;
        if from < 0 || self.has_using_clause(select)? {
            return Ok(None);
        }
        let query_end = self.struct_star_query_end(select)?;
        let from_end = self.struct_star_from_end(from, query_end, depth)?;
        for i in from..from_end {
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_keyword("PIVOT") {
                return Ok(None);
            }
        }
        let sources = self.projection_sources(from, depth)?;
        let mut columns = Vec::new();
        let mut offset = 0;
        let mut any_unpivot = false;
        for index in 0..sources.len() {
            let source = &sources[index];
            let Some(source_columns) = self.source_written_columns(source, select)? else {
                return Ok(None);
            };
            let segment_start = source.next_token.max(from);
            let segment_end = if index + 1 < sources.len() {
                sources[index + 1].start_token
            } else {
                from_end
            };
            let mut unpivot = -1;
            let mut unpivot_count = 0;
            for i in segment_start..segment_end {
                if self.parenthesis_depth(i)? == depth
                    && self.tokens[i as usize].is_keyword("UNPIVOT")
                {
                    unpivot_count += 1;
                    if unpivot < 0 {
                        unpivot = i;
                    }
                }
            }
            if unpivot_count > 1 {
                return Ok(None);
            }
            if unpivot >= 0 {
                let Some(shaped) =
                    self.unpivot_clause_fields(unpivot, segment_end, depth, &source_columns)?
                else {
                    return Ok(None);
                };
                for i in 0..shaped.fields.len() {
                    columns.push(StarColumn {
                        name: shaped.fields[i].clone(),
                        reference: position_reference(offset + shaped.positions[i]),
                    });
                }
                offset += shaped.fields.len() as i32;
                any_unpivot = true;
                continue;
            }
            for (i, column) in source_columns.iter().enumerate() {
                columns.push(StarColumn {
                    name: column.clone(),
                    reference: position_reference(offset + i as i32 + 1),
                });
            }
            offset += source_columns.len() as i32;
        }
        Ok(if any_unpivot { Some(columns) } else { None })
    }

    pub(crate) fn unpivot_clause_fields(
        &mut self,
        unpivot: i32,
        segment_end: i32,
        depth: i32,
        base_fields: &[String],
    ) -> Res<Option<UnpivotFields>> {
        let mut open = -1;
        for i in unpivot + 1..segment_end {
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_punct("(") {
                open = i;
                break;
            }
        }
        if open < 0 {
            return Ok(None);
        }
        let close = self.matching_paren(open)?;
        if close < 0 || close >= segment_end {
            return Ok(None);
        }
        let contents_depth = depth + 1;
        let for_keyword = self.keyword_at_depth(open + 1, close, contents_depth, "FOR")?;
        if for_keyword < 0 {
            return Ok(None);
        }
        let mut values = Vec::new();
        for token in self.significant_2(open + 1, for_keyword) {
            if token.kind == Kind::Ident || token.kind == Kind::Qident {
                values.push(token.identifier_text().to_string());
            }
        }
        let name_index = self.next_significant(for_keyword + 1, close);
        if name_index < 0 || !is_name(&self.tokens[name_index as usize]) {
            return Ok(None);
        }
        let name = self.tokens[name_index as usize]
            .identifier_text()
            .to_string();
        let in_keyword = self.keyword_at_depth(name_index + 1, close, contents_depth, "IN")?;
        let list_open = if in_keyword < 0 {
            -1
        } else {
            self.next_significant(in_keyword + 1, close)
        };
        if list_open < 0 || !self.tokens[list_open as usize].is_punct("(") {
            return Ok(None);
        }
        let list_close = self.matching_paren(list_open)?;
        let mut consumed = IndexSet::new();
        for i in list_open + 1..list_close {
            if is_name(&self.tokens[i as usize]) {
                consumed.insert(self.tokens[i as usize].identifier_text().to_lowercase());
            }
        }
        let mut remaining = Vec::new();
        for field in base_fields {
            if !consumed.contains(&field.to_lowercase()) {
                remaining.push(field.clone());
            }
        }
        let mut fields = remaining.clone();
        let mut positions: Vec<i32> = (1..=remaining.len() as i32).collect();
        let name_position = remaining.len() as i32 + 1;
        for (i, value) in values.iter().enumerate() {
            fields.push(value.clone());
            positions.push(name_position + 1 + i as i32);
        }
        fields.push(name);
        positions.push(name_position);
        Ok(Some(UnpivotFields { fields, positions }))
    }

    pub(crate) fn rewrite_unpivot_stars(&mut self) -> Res<()> {
        let mut select = self.tokens.len() as i32;
        loop {
            select -= 1;
            if select < 0 {
                break;
            }
            if !self.tokens[select as usize].is_keyword("SELECT") {
                continue;
            }
            let Some(unpivot_columns) = self.unpivot_star_columns(select)? else {
                continue;
            };
            let Some(items) = self.select_items(select) else {
                continue;
            };
            for item in items.iter().rev() {
                let star = self.projection_star_index(item);
                if star < 0 {
                    continue;
                }
                let dot = self.significant_before(star);
                if dot >= 0 && self.tokens[dot as usize].is_punct(".") {
                    continue;
                }
                let mut excluded = IndexSet::new();
                let mut replaced: IndexMap<String, Vec<Tok>> = IndexMap::new();
                let mut clause = self.next_significant(star + 1, item[1]);
                if clause >= 0 && self.tokens[clause as usize].is_keyword("EXCEPT") {
                    let open = self.next_significant(clause + 1, item[1]);
                    if open < 0 || !self.tokens[open as usize].is_punct("(") {
                        continue;
                    }
                    let close = self.matching_paren(open)?;
                    for token in self.significant_2(open + 1, close) {
                        if token.kind != Kind::Ident && token.kind != Kind::Qident {
                            continue;
                        }
                        let name = token.identifier_text();
                        if !unpivot_columns
                            .iter()
                            .any(|column| equals_ignore_case(&column.name, name))
                        {
                            return Err(invalid_query(format!(
                                "Column {name} in SELECT * EXCEPT list does not exist"
                            )));
                        }
                        excluded.insert(name.to_lowercase());
                    }
                    clause = self.next_significant(close + 1, item[1]);
                }
                if clause >= 0 && self.tokens[clause as usize].is_keyword("REPLACE") {
                    let open = self.next_significant(clause + 1, item[1]);
                    if open >= 0 && self.tokens[open as usize].is_punct("(") {
                        let close = self.matching_paren(open)?;
                        self.collect_replace_entries(open, close, &mut replaced);
                    }
                }
                let mut kept = Vec::new();
                let mut kept_names = Vec::new();
                for (position, column) in unpivot_columns.iter().enumerate() {
                    if !excluded.contains(&column.name.to_lowercase()) {
                        kept.push(position);
                        kept_names.push(column.name.clone());
                    }
                }
                if kept.is_empty() {
                    return Err(invalid_query(
                        "SELECT * expands to zero columns after applying EXCEPT",
                    ));
                }
                let names = big_query_output_names(&kept_names);
                let mut replacement = vec![space()];
                for position in 0..kept.len() {
                    if position > 0 {
                        replacement.extend(comma_separator());
                    }
                    let name = &names[position];
                    let Some(expression) = replaced.get(&kept_names[position].to_lowercase())
                    else {
                        replacement.extend(aliased_column(
                            &unpivot_columns[kept[position]].reference,
                            name,
                        ));
                        continue;
                    };
                    replacement.extend(expression.iter().cloned());
                    replacement.push(space());
                    replacement.push(Token::new(Kind::Ident, "AS", Some("AS".to_string())));
                    replacement.push(space());
                    replacement.push(Token::new(
                        Kind::Qident,
                        quote_ident(name),
                        Some(name.clone()),
                    ));
                }
                replacement.push(space());
                self.tokens
                    .splice(item[0] as usize..item[1] as usize, replacement);
            }
        }
        Ok(())
    }

    fn collect_replace_entries(
        &mut self,
        open: i32,
        close: i32,
        replaced: &mut IndexMap<String, Vec<Tok>>,
    ) {
        for range in self.replace_entry_ranges(open + 1, close) {
            let as_ = self.top_level_as(range[0], range[1]);
            let target = if as_ < 0 {
                -1
            } else {
                self.next_significant(as_ + 1, range[1])
            };
            let first = self.next_significant(range[0], if as_ < 0 { range[1] } else { as_ });
            if target < 0 || first < 0 || !is_name(&self.tokens[target as usize]) {
                continue;
            }
            let mut end = as_;
            while end > first && self.tokens[(end - 1) as usize].kind == Kind::Space {
                end -= 1;
            }
            replaced.insert(
                self.tokens[target as usize]
                    .identifier_text()
                    .to_lowercase(),
                self.tokens[first as usize..end as usize].to_vec(),
            );
        }
    }

    pub(crate) fn validate_pivot_references_0(&mut self) -> Res<()> {
        let mut select = 0;
        while (select as usize) < self.tokens.len() {
            if !self.tokens[select as usize].is_keyword("SELECT") {
                select += 1;
                continue;
            }
            let depth = self.parenthesis_depth(select)?;
            let from = self.names_from_clause(select, depth)?;
            if from < 0 || !self.pivot_in_from(select, depth)? {
                select += 1;
                continue;
            }
            let end = self.struct_star_query_end(select)?;
            let mut i = from - 1;
            loop {
                i += 1;
                if i >= end {
                    break;
                }
                if self.parenthesis_depth(i)? != depth {
                    continue;
                }
                let pivot = self.tokens[i as usize].is_keyword("PIVOT");
                let unpivot = self.tokens[i as usize].is_keyword("UNPIVOT");
                if !pivot && !unpivot {
                    continue;
                }
                let open = self.next_significant(i + 1, end);
                if open < 0 || !self.tokens[open as usize].is_punct("(") {
                    continue;
                }
                let close = self.matching_paren(open)?;
                if close < 0 {
                    continue;
                }
                let mut base = None;
                for source in self.projection_sources(from, depth)? {
                    if source.start_token < i {
                        base = Some(source);
                    }
                }
                let Some(base) = base else {
                    continue;
                };
                let Some(columns) = self.source_written_columns(&base, select)? else {
                    continue;
                };
                let counts = name_counts(&columns);
                let contents_depth = self.parenthesis_depth(open)? + 1;
                if pivot {
                    let for_keyword =
                        self.keyword_at_depth(open + 1, close, contents_depth, "FOR")?;
                    let aggregates_end = if for_keyword < 0 { close } else { for_keyword };
                    self.validate_pivot_references_5(
                        open + 1,
                        aggregates_end,
                        contents_depth,
                        select,
                        &counts,
                    )?;
                    let column = if for_keyword < 0 {
                        -1
                    } else {
                        self.next_significant(for_keyword + 1, close)
                    };
                    if column >= 0 && is_name(&self.tokens[column as usize]) {
                        let token = self.tokens[column as usize].clone();
                        self.validate_pivot_name(&token, &counts)?;
                    }
                } else {
                    let in_keyword =
                        self.keyword_at_depth(open + 1, close, contents_depth, "IN")?;
                    let list_open = if in_keyword < 0 {
                        -1
                    } else {
                        self.next_significant(in_keyword + 1, close)
                    };
                    if list_open >= 0 && self.tokens[list_open as usize].is_punct("(") {
                        let list_close = self.matching_paren(list_open)?;
                        self.validate_pivot_references_5(
                            list_open + 1,
                            list_close,
                            contents_depth + 1,
                            select,
                            &counts,
                        )?;
                    }
                }
                i = close;
            }
            select += 1;
        }
        Ok(())
    }

    pub(crate) fn validate_pivot_references_5(
        &mut self,
        start: i32,
        end: i32,
        depth: i32,
        select: i32,
        counts: &IndexMap<String, i32>,
    ) -> Res<()> {
        for i in start..end {
            if self.parenthesis_depth(i)? < depth
                || self.inside_nested_query(i, select)
                || !self.is_reference_name(i, end, &IndexSet::new())
            {
                continue;
            }
            let token = self.tokens[i as usize].clone();
            self.validate_pivot_name(&token, counts)?;
        }
        Ok(())
    }

    pub(crate) fn validate_pivot_name(
        &mut self,
        token: &Tok,
        counts: &IndexMap<String, i32>,
    ) -> Res<()> {
        let name = token.identifier_text();
        if counts.get(&name.to_lowercase()).copied().unwrap_or(0) > 1 {
            return Err(invalid_query(format!("Column name {name} is ambiguous")));
        }
        Ok(())
    }

    pub(crate) fn keyword_at_depth(
        &mut self,
        start: i32,
        end: i32,
        depth: i32,
        keyword: &str,
    ) -> Res<i32> {
        for i in start..end {
            if self.parenthesis_depth(i)? == depth
                && self.tokens[i as usize].is_keyword(keyword)
                && !self.is_preceded_by_dot(i)
            {
                return Ok(i);
            }
        }
        Ok(-1)
    }

    pub(crate) fn validate_source_star_lists(&mut self) -> Res<()> {
        let mut select = 0;
        while (select as usize) < self.tokens.len() {
            if self.tokens[select as usize].is_keyword("SELECT")
                && let Some(items) = self.select_items(select) {
                    for item in &items {
                        self.validate_source_star_list(select, item)?;
                    }
                }
            select += 1;
        }
        Ok(())
    }

    pub(crate) fn validate_source_star_list(&mut self, select: i32, item: &[i32]) -> Res<()> {
        let star = self.projection_star_index(item);
        if star < 0 || !self.source_star(select, star)? {
            return Ok(());
        }
        let Some(fields) = self.star_source_written_columns(select, item)? else {
            return Ok(());
        };
        let counts = name_counts(&fields);
        let clause = self.next_significant(star + 1, item[1]);
        if clause < 0 {
            return Ok(());
        }
        let mut excluded = IndexSet::new();
        let mut replace = clause;
        if self.tokens[clause as usize].is_keyword("EXCEPT") {
            let open = self.next_significant(clause + 1, item[1]);
            if open < 0 || !self.tokens[open as usize].is_punct("(") {
                return Ok(());
            }
            let close = self.matching_paren(open)?;
            for token in self.significant_2(open + 1, close) {
                if token.kind != Kind::Ident && token.kind != Kind::Qident {
                    continue;
                }
                let key = token.identifier_text().to_lowercase();
                if !counts.contains_key(&key) {
                    return Err(invalid_query(format!(
                        "Column {} in SELECT * EXCEPT list does not exist",
                        token.identifier_text()
                    )));
                }
                excluded.insert(key);
            }
            replace = self.next_significant(close + 1, item[1]);
        }
        if replace < 0 || !self.tokens[replace as usize].is_keyword("REPLACE") {
            return Ok(());
        }
        let open = self.next_significant(replace + 1, item[1]);
        if open < 0 || !self.tokens[open as usize].is_punct("(") {
            return Ok(());
        }
        let close = self.matching_paren(open)?;
        for target in self.replace_target_names(open, close) {
            let key = target.to_lowercase();
            let Some(&count) = counts.get(&key) else {
                return Err(invalid_query(format!(
                    "Column {target} in SELECT * REPLACE list does not exist"
                )));
            };
            if excluded.contains(&key) {
                return Err(invalid_query(format!(
                    "Column {target} cannot occur in both SELECT * EXCEPT and REPLACE"
                )));
            }
            if count > 1 {
                return Err(invalid_query(format!(
                    "Column {target} in SELECT * REPLACE list is ambiguous"
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn rewrite_source_star_exclusions(&mut self) -> Res<()> {
        let mut select = self.tokens.len() as i32;
        loop {
            select -= 1;
            if select < 0 {
                break;
            }
            if !self.tokens[select as usize].is_keyword("SELECT") {
                continue;
            }
            let Some(items) = self.select_items(select) else {
                continue;
            };
            for item in items.iter().rev() {
                let star = self.projection_star_index(item);
                if star < 0 {
                    continue;
                }
                let Some(shape) = self.star_shape(select, star)? else {
                    continue;
                };
                let columns = &shape.columns;
                let fields = star_column_names(columns);
                let mut excluded = IndexSet::new();
                let mut replaced: IndexMap<String, Vec<Tok>> = IndexMap::new();
                let mut clause = self.next_significant(star + 1, item[1]);
                if clause >= 0 && self.tokens[clause as usize].is_keyword("EXCEPT") {
                    let open = self.next_significant(clause + 1, item[1]);
                    if open < 0 || !self.tokens[open as usize].is_punct("(") {
                        continue;
                    }
                    let close = self.matching_paren(open)?;
                    for token in self.significant_2(open + 1, close) {
                        if token.kind == Kind::Ident || token.kind == Kind::Qident {
                            excluded.insert(token.identifier_text().to_lowercase());
                        }
                    }
                    clause = self.next_significant(close + 1, item[1]);
                }
                if clause >= 0 && self.tokens[clause as usize].is_keyword("REPLACE") {
                    let open = self.next_significant(clause + 1, item[1]);
                    if open >= 0 && self.tokens[open as usize].is_punct("(") {
                        let close = self.matching_paren(open)?;
                        self.collect_replace_entries(open, close, &mut replaced);
                    }
                }
                if excluded.is_empty() && replaced.is_empty() {
                    continue;
                }
                let mut kept = Vec::new();
                let mut kept_names = Vec::new();
                for (position, field) in fields.iter().enumerate() {
                    if !excluded.contains(&field.to_lowercase()) {
                        kept.push(position);
                        kept_names.push(field.clone());
                    }
                }
                if kept.is_empty() {
                    return Err(invalid_query(if shape.qualified {
                        "SELECT .* expands to zero columns after applying EXCEPT"
                    } else {
                        "SELECT * expands to zero columns after applying EXCEPT"
                    }));
                }
                if kept.len() == fields.len()
                    || !name_counts(&fields).values().any(|&count| count > 1)
                {
                    continue;
                }
                let names = big_query_output_names(&kept_names);
                let mut replacement = vec![space()];
                for position in 0..kept.len() {
                    if position > 0 {
                        replacement.extend(comma_separator());
                    }
                    let name = &names[position];
                    if let Some(expression) = replaced.get(&kept_names[position].to_lowercase()) {
                        replacement.extend(expression.iter().cloned());
                        replacement.push(space());
                        replacement.push(Token::new(Kind::Ident, "AS", Some("AS".to_string())));
                        replacement.push(space());
                        replacement.push(Token::new(
                            Kind::Qident,
                            quote_ident(name),
                            Some(name.clone()),
                        ));
                        continue;
                    }
                    replacement.extend(aliased_column(&columns[kept[position]].reference, name));
                }
                replacement.push(space());
                self.tokens
                    .splice(item[0] as usize..item[1] as usize, replacement);
            }
        }
        Ok(())
    }

    pub(crate) fn star_shape(&mut self, select: i32, star: i32) -> Res<Option<StarShape>> {
        let depth = self.parenthesis_depth(select)?;
        if self.pivot_in_from(select, depth)? {
            return Ok(None);
        }
        let from = self.names_from_clause(select, depth)?;
        if from < 0 {
            return Ok(None);
        }
        let dot = self.significant_before(star);
        let last = if dot >= 0 && self.tokens[dot as usize].is_punct(".") {
            self.significant_before(dot)
        } else {
            -1
        };
        let before_last = if last < 0 {
            -1
        } else {
            self.significant_before(last)
        };
        if last >= 0 && before_last >= 0 && self.tokens[before_last as usize].is_punct(".") {
            return Ok(None);
        }
        let sources = self.projection_sources(from, depth)?;
        if last >= 0 && dot >= 0 && self.tokens[dot as usize].is_punct(".") {
            if !is_name(&self.tokens[last as usize]) {
                return Ok(None);
            }
            let alias = self.tokens[last as usize].identifier_text().to_string();
            let mut offset = 0;
            for source in &sources {
                let Some(columns) = self.source_written_columns(source, select)? else {
                    return Ok(None);
                };
                if source
                    .alias
                    .as_deref()
                    .is_some_and(|a| equals_ignore_case(a, &alias))
                {
                    let mut shaped = Vec::with_capacity(columns.len());
                    for (index, column) in columns.iter().enumerate() {
                        shaped.push(StarColumn {
                            name: column.clone(),
                            reference: position_reference(offset + index as i32 + 1),
                        });
                    }
                    return Ok(Some(StarShape {
                        columns: shaped,
                        qualified: true,
                    }));
                }
                offset += columns.len() as i32;
            }
            return Ok(None);
        }
        if self.has_using_clause(select)? {
            if !self.using_only_joins(select, depth)? {
                return Ok(None);
            }
            let shaped = self.using_star_columns_3(select, star, &sources)?;
            return Ok(shaped.map(|columns| StarShape {
                columns,
                qualified: false,
            }));
        }
        let mut columns = Vec::new();
        let mut position = 1;
        for source in &sources {
            let Some(source_columns) = self.source_written_columns(source, select)? else {
                return Ok(None);
            };
            for column in source_columns {
                columns.push(StarColumn {
                    name: column,
                    reference: position_reference(position),
                });
                position += 1;
            }
        }
        Ok(if columns.is_empty() {
            None
        } else {
            Some(StarShape {
                columns,
                qualified: false,
            })
        })
    }
}
