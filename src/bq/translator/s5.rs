use super::*;
use crate::bq::meta::quote_ident;

pub(crate) static SORT_MODIFIERS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    ["ASC", "DESC", "NULLS", "FIRST", "LAST"]
        .into_iter()
        .collect()
});

#[derive(Debug, Clone)]
pub(crate) struct ReferenceScope {
    pub(crate) select: i32,
    pub(crate) written: IndexMap<String, i32>,
    pub(crate) generated: IndexSet<String>,
    pub(crate) sources: Option<IndexMap<String, i32>>,
    pub(crate) source_generated: IndexSet<String>,
    pub(crate) alias_columns: IndexMap<String, IndexMap<String, i32>>,
}

#[derive(Debug, Clone)]
pub(crate) struct ReferenceRange {
    pub(crate) start: i32,
    pub(crate) end: i32,
    pub(crate) aliases_hidden: bool,
    pub(crate) group_by: bool,
}

pub(crate) fn source_has_column(sources: &StructStarSources, name: &str) -> bool {
    let key = jlower(name);
    if sources.range_variables.contains(&key) || sources.using_sources.contains_key(&key) {
        return true;
    }
    for columns in sources.columns_by_alias.values() {
        if columns.contains(&key) {
            return true;
        }
    }
    false
}

impl<'a> Translator<'a> {
    pub(crate) fn using_only_joins(&mut self, select: i32, depth: i32) -> Res<bool> {
        let from = self.names_from_clause(select, depth)?;
        if from < 0 {
            return Ok(false);
        }
        let sources = self.projection_sources(from, depth)?;
        if sources.len() < 2 {
            return Ok(false);
        }
        for index in 1..sources.len() {
            if self
                .using_columns_after_source(&sources[index], depth)?
                .is_empty()
            {
                return Ok(false);
            }
        }
        let query_end = self.struct_star_query_end(select)?;
        let from_end = self.struct_star_from_end(from, query_end, depth)?;
        for i in from..from_end {
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_punct(",") {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(crate) fn using_star_columns_2(
        &mut self,
        select: i32,
        star: i32,
    ) -> Res<Option<Vec<String>>> {
        let sources = self.projection_sources_for_star(star)?;
        self.using_star_column_names(select, star, &sources)
    }

    pub(crate) fn using_star_column_names(
        &mut self,
        select: i32,
        star: i32,
        sources: &[ProjectionSource],
    ) -> Res<Option<Vec<String>>> {
        let Some(columns) = self.using_star_columns_3(select, star, sources)? else {
            return Ok(None);
        };
        let mut names = Vec::with_capacity(columns.len());
        for column in &columns {
            names.push(column.name.clone());
        }
        Ok(Some(names))
    }

    pub(crate) fn using_star_columns_3(
        &mut self,
        select: i32,
        star: i32,
        sources: &[ProjectionSource],
    ) -> Res<Option<Vec<StarColumn>>> {
        let merged = self.using_projections_for_star(star, sources)?;
        let mut merged_names: IndexSet<String> = IndexSet::new();
        let mut skipped: IndexMap<i32, IndexSet<String>> = IndexMap::new();
        for projection in &merged {
            let key = jlower(&projection.name);
            merged_names.insert(key.clone());
            for participant in &projection.sources {
                skipped
                    .entry(participant.start_token)
                    .or_default()
                    .insert(key.clone());
            }
        }
        let mut columns = Vec::new();
        for projection in &merged {
            columns.push(StarColumn {
                name: projection.name.clone(),
                reference: name_reference(&projection.name),
            });
        }
        let mut offset = 0;
        for source in sources {
            let Some(source_columns) = self.source_written_columns(source, select)? else {
                return Ok(None);
            };
            let skip = skipped
                .get(&source.start_token)
                .cloned()
                .unwrap_or_default();
            for (index, column) in source_columns.iter().enumerate() {
                if skip.contains(&jlower(column)) {
                    continue;
                }
                let unrelated_merged_name = merged_names.contains(&jlower(column));
                if unrelated_merged_name {
                    return Ok(None);
                }
                columns.push(StarColumn {
                    name: column.clone(),
                    reference: position_reference(offset + index as i32 + 1),
                });
            }
            offset += source_columns.len() as i32;
        }
        Ok(Some(columns))
    }

    pub(crate) fn source_star(&mut self, select: i32, star: i32) -> Res<bool> {
        let dot = self.significant_before(star);
        if dot < 0 || !self.tokens[dot as usize].is_punct(".") {
            return Ok(true);
        }
        let last = self.significant_before(dot);
        let before_last = if last < 0 {
            -1
        } else {
            self.significant_before(last)
        };
        if last < 0
            || !is_name(&self.tokens[last as usize])
            || before_last >= 0 && self.tokens[before_last as usize].is_punct(".")
        {
            return Ok(false);
        }
        Ok(self.qualified_star_written_columns(select, star)?.is_some())
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn validate_generated_order_by_names(
        &mut self,
        select: i32,
        start: i32,
        end: i32,
        query_depth: i32,
        written: &[String],
        names: &[String],
        sources: Option<&StructStarSources>,
    ) -> Res<()> {
        let mut written_names: IndexSet<String> = IndexSet::new();
        for name in written {
            written_names.insert(jlower(name));
        }
        let mut generated: IndexSet<String> = IndexSet::new();
        for name in names {
            if !written_names.contains(&jlower(name)) {
                generated.insert(jlower(name));
            }
        }
        if generated.is_empty() {
            return Ok(());
        }
        let order = self.struct_star_clause_start(start, end, query_depth, "ORDER")?;
        if order < 0 {
            return Ok(());
        }
        let by = self.next_significant(order + 1, end);
        if by < 0 || !self.tokens[by as usize].is_keyword("BY") {
            return Ok(());
        }
        let order_end = self.clause_end(by + 1, query_depth)?.min(end);
        for range in self.top_level_ranges(by + 1, order_end, query_depth)? {
            for i in range[0]..range[1] {
                if self.inside_nested_query(i, select) || !self.is_bare_order_name(i, range[1]) {
                    continue;
                }
                let token = self.tokens[i as usize].clone();
                let name = jlower(token.identifier_text());
                if written_names.contains(&name) || !generated.contains(&name) {
                    continue;
                }
                if let Some(sources) = sources
                    && sources.all_known
                    && !source_has_column(sources, &name)
                {
                    return Err(invalid_query(format!(
                        "Unrecognized name: {}",
                        token.identifier_text()
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn is_bare_order_name(&mut self, index: i32, end: i32) -> bool {
        let token = self.tokens[index as usize].clone();
        if !is_name(&token) || self.is_preceded_by_dot(index) || is_order_modifier(&token) {
            return false;
        }
        let next = self.next_significant(index + 1, end);
        if next >= 0 && self.tokens[next as usize].is_punct("(") {
            return false;
        }
        let before = self.significant_before(index);
        before < 0 || !self.tokens[before as usize].is_keyword("AS")
    }

    pub(crate) fn validate_source_references_0(&mut self) -> Res<()> {
        let mut select = 0;
        while select < self.tokens.len() as i32 {
            if self.tokens[select as usize].is_keyword("SELECT") {
                self.validate_source_references_1(select)?;
            }
            select += 1;
        }
        Ok(())
    }

    pub(crate) fn group_by_select_alias_positions_0(&mut self) -> Res<()> {
        let mut select = 0;
        while select < self.tokens.len() as i32 {
            if self.tokens[select as usize].is_keyword("SELECT") {
                self.group_by_select_alias_positions_1(select)?;
            }
            select += 1;
        }
        Ok(())
    }

    pub(crate) fn group_by_select_alias_positions_1(&mut self, select: i32) -> Res<()> {
        let Some(items) = self.select_items(select) else {
            return Ok(());
        };
        if items.iter().any(|item| self.expands_star(item)) {
            return Ok(());
        }
        let depth = self.parenthesis_depth(select)?;
        let tail_start = items[items.len() - 1][1];
        let query_end = self.struct_star_query_end(select)?;
        let mut end = self.struct_star_arm_end(tail_start, query_end, depth)?;
        end = self.struct_star_set_operation_tail(select, tail_start, end, depth)?;
        let group = self.struct_star_clause_start(tail_start, end, depth, "GROUP")?;
        let by = if group < 0 {
            -1
        } else {
            self.next_significant(group + 1, end)
        };
        if by < 0 || !self.tokens[by as usize].is_keyword("BY") {
            return Ok(());
        }
        let group_end = self.clause_end(by + 1, depth)?.min(end);
        for group_item in self.top_level_ranges(by + 1, group_end, depth)? {
            let name = self.next_significant(group_item[0], group_item[1]);
            if name < 0
                || self.significant_2(group_item[0], group_item[1]).len() != 1
                || !is_name(&self.tokens[name as usize])
                || self.tokens[name as usize].is_keyword(ALL)
            {
                continue;
            }
            let text = self.tokens[name as usize].identifier_text().to_string();
            let position = self.select_alias_position(&items, &text, false)?;
            if position > 0 {
                self.tokens[name as usize] = Token::new(Kind::Number, position.to_string(), None);
            }
        }
        Ok(())
    }

    pub(crate) fn order_by_expression_select_aliases_0(&mut self) -> Res<()> {
        let mut select = self.tokens.len() as i32 - 1;
        while select >= 0 {
            if self.tokens[select as usize].is_keyword("SELECT") {
                self.order_by_expression_select_aliases_1(select)?;
            }
            select -= 1;
        }
        Ok(())
    }

    pub(crate) fn order_by_expression_select_aliases_1(&mut self, select: i32) -> Res<()> {
        let Some(items) = self.select_items(select) else {
            return Ok(());
        };
        if items.iter().any(|item| self.expands_star(item)) || self.follows_set_operator(select) {
            return Ok(());
        }
        let depth = self.parenthesis_depth(select)?;
        let tail_start = items[items.len() - 1][1];
        let query_end = self.struct_star_query_end(select)?;
        let end = self.struct_star_arm_end(tail_start, query_end, depth)?;
        if self.struct_star_set_operation_tail(select, tail_start, end, depth)? != end {
            return Ok(());
        }
        let order = self.struct_star_clause_start(tail_start, end, depth, "ORDER")?;
        let by = if order < 0 {
            -1
        } else {
            self.next_significant(order + 1, end)
        };
        if by < 0 || !self.tokens[by as usize].is_keyword("BY") {
            return Ok(());
        }
        let order_end = self.clause_end(by + 1, depth)?.min(end);
        let order_items = self.top_level_ranges(by + 1, order_end, depth)?;
        for k in (0..order_items.len()).rev() {
            let order_item = &order_items[k];
            let significant = self.significant_2(order_item[0], order_item[1]);
            if significant
                .iter()
                .skip(1)
                .all(|token| SORT_MODIFIERS.contains(token.upper().as_str()))
            {
                continue;
            }
            let mut i = order_item[1] - 1;
            while i >= order_item[0] {
                let token = self.tokens[i as usize].clone();
                if !is_name(&token)
                    || self.parenthesis_depth(i)? < depth
                    || self.inside_aggregate_or_query(i, order_item[0])?
                {
                    i -= 1;
                    continue;
                }
                let before = self.significant_before(i);
                let after = self.next_significant(i + 1, self.tokens.len() as i32);
                if before >= 0 && self.tokens[before as usize].is_punct(".")
                    || after >= 0
                        && (self.tokens[after as usize].is_punct(".")
                            || self.tokens[after as usize].is_punct("("))
                    || self.syntax_name(i, before, after)?
                {
                    i -= 1;
                    continue;
                }
                if let Some(replacement) =
                    self.aliased_expression(&items, token.identifier_text())?
                {
                    let at = i as usize;
                    self.tokens.splice(at..at + 1, replacement);
                }
                i -= 1;
            }
        }
        Ok(())
    }

    pub(crate) fn syntax_name(&mut self, index: i32, before: i32, _after: i32) -> Res<bool> {
        let size = self.tokens.len() as i32;
        if before >= 0 && self.tokens[before as usize].is_keyword("AS")
            || self.is_interval_part_syntax(index)
            || self.is_date_part_syntax(index, size)
        {
            return Ok(true);
        }
        let mut i = index - 1;
        while i >= 0 {
            let token = self.tokens[i as usize].clone();
            if token.is_punct(")") {
                i = self.opening_for(i, "(", ")")?;
                if i < 0 {
                    return Ok(false);
                }
            } else if token.is_punct(">") && self.type_angle_open(i) >= 0 {
                i = self.type_angle_open(i);
            } else if token.is_punct("<") {
                let keyword = self.significant_before(i);
                if keyword >= 0
                    && (self.tokens[keyword as usize].is_keyword("STRUCT")
                        || self.tokens[keyword as usize].is_keyword("ARRAY"))
                {
                    return Ok(true);
                }
            } else if token.is_punct("(") {
                return Ok(false);
            }
            i -= 1;
        }
        Ok(false)
    }

    pub(crate) fn inside_aggregate_or_query(&mut self, index: i32, start: i32) -> Res<bool> {
        let mut open = index;
        loop {
            open = self.opener_before(open);
            if open < start {
                break;
            }
            if self.tokens[open as usize].is_punct("(") {
                let name = self.significant_before(open);
                if name >= 0
                    && STRUCT_STAR_AGGREGATES.contains(self.tokens[name as usize].upper().as_str())
                {
                    return Ok(true);
                }
                let close = self.matching_paren(open)?;
                if self.is_query(open + 1, close)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(crate) fn aliased_expression(
        &mut self,
        items: &[Vec<i32>],
        name: &str,
    ) -> Res<Option<Vec<Tok>>> {
        let position = self.select_alias_position(items, name, true)?;
        if position <= 0 {
            return Ok(None);
        }
        let item = &items[(position - 1) as usize];
        let as_ = self.top_level_as(item[0], item[1]);
        let alias = if as_ >= 0 {
            as_
        } else {
            self.implicit_select_alias(item[0], item[1])
        };
        let expression_end = if alias >= 0 { alias } else { item[1] };
        for i in item[0]..expression_end {
            let token = &self.tokens[i as usize];
            if token.kind == Kind::PositionalParam
                || VOLATILE_FUNCTIONS.contains(token.upper().as_str())
            {
                return Ok(None);
            }
        }
        let text = self.text_2(item[0], expression_end);
        Ok(Some(Lexer::new(&format!("({})", jtrim(&text))).tokenize()?))
    }

    pub(crate) fn select_alias_position(
        &mut self,
        items: &[Vec<i32>],
        name: &str,
        aggregates: bool,
    ) -> Res<i32> {
        let mut found: i32 = -1;
        for (index, item) in items.iter().enumerate() {
            if self.names_output(item)
                && self
                    .output_name_text(item[0], item[1])
                    .is_some_and(|text| equals_ignore_case(name, &text))
            {
                if found >= 0 {
                    return Ok(-1);
                }
                found = index as i32;
            }
        }
        if found < 0 {
            return Ok(-1);
        }
        let item = &items[found as usize];
        let as_ = self.top_level_as(item[0], item[1]);
        let alias = if as_ >= 0 {
            as_
        } else {
            self.implicit_select_alias(item[0], item[1])
        };
        let expression_end = if alias >= 0 { alias } else { item[1] };
        let expression = self.significant_2(item[0], expression_end);
        let same_column = expression.len() == 1
            && is_name(&expression[0])
            && equals_ignore_case(expression[0].identifier_text(), name);
        let first = self.next_significant(item[0], expression_end);
        if same_column
            || first < 0
            || !aggregates && self.struct_star_aggregates(first, expression_end)?
            || self.has_window_expression(item[0], expression_end)?
        {
            return Ok(-1);
        }
        Ok(found + 1)
    }

    pub(crate) fn names_output(&mut self, item: &[i32]) -> bool {
        if self.top_level_as(item[0], item[1]) >= 0
            || self.implicit_select_alias(item[0], item[1]) >= 0
        {
            return true;
        }
        let significant = self.significant_2(item[0], item[1]);
        !significant.is_empty()
            && (parenthesized_path(&significant).is_some()
                || significant[significant.len() - 1].kind == Kind::Raw)
    }

    pub(crate) fn validate_source_references_1(&mut self, select: i32) -> Res<()> {
        let Some(items) = self.select_items(select) else {
            return Ok(());
        };
        let depth = self.parenthesis_depth(select)?;
        let tail_start = items[items.len() - 1][1];
        let query_end = self.struct_star_query_end(select)?;
        let mut end = self.struct_star_arm_end(tail_start, query_end, depth)?;
        end = self.struct_star_set_operation_tail(select, tail_start, end, depth)?;
        let sources = self.source_column_counts(select)?;
        let written_names = self.ordered_written_output_names(select, Some(&items[..]))?;
        let written = match &written_names {
            None => self.written_output_name_counts(select, &items)?,
            Some(names) => name_counts(names),
        };
        let generated = match &written_names {
            None => IndexSet::new(),
            Some(names) => generated_names(names),
        };
        let source_generated = self.source_generated_names(select)?;
        let alias_columns = self.source_alias_column_counts(select, depth)?;
        let implicit_aliases = self.implicit_alias_tokens(&items);
        let scope = ReferenceScope {
            select,
            written,
            generated,
            sources,
            source_generated,
            alias_columns,
        };
        for range in self.reference_ranges(select, &items, depth, end)? {
            if range.group_by {
                self.validate_group_by_references(&range, &scope, depth)?;
                continue;
            }
            self.validate_reference_names(
                range.start,
                range.end,
                range.aliases_hidden,
                &scope,
                &implicit_aliases,
            )?;
        }
        Ok(())
    }

    pub(crate) fn validate_reference_names(
        &mut self,
        start: i32,
        end: i32,
        aliases_hidden: bool,
        scope: &ReferenceScope,
        implicit_aliases: &IndexSet<i32>,
    ) -> Res<()> {
        let mut i = start;
        while i < end {
            if self.tokens[i as usize].is_keyword("STRUCT")
                || self.tokens[i as usize].is_keyword("ARRAY")
            {
                let angle = self.next_significant(i + 1, end);
                let close = if angle >= 0 && self.tokens[angle as usize].is_punct("<") {
                    self.matching_type_angle(angle)
                } else {
                    -1
                };
                if close > i {
                    i = close + 1;
                    continue;
                }
            }
            if self.is_preceded_by_dot(i)
                || self.inside_nested_query(i, scope.select)
                || !self.is_reference_name(i, end, implicit_aliases)
            {
                i += 1;
                continue;
            }
            let token = self.tokens[i as usize].clone();
            let name = token.identifier_text();
            let key = jlower(name);
            let dot = self.next_significant(i + 1, end);
            if dot >= 0 && self.tokens[dot as usize].is_punct(".") {
                if self.ambiguous_field(&scope.alias_columns, &key, dot, end)? {
                    i += 1;
                    continue;
                }
                if scope.alias_columns.contains_key(&key) {
                    i += 1;
                    continue;
                }
            }
            let Some(sources) = &scope.sources else {
                i += 1;
                continue;
            };
            let occurrences = sources.get(&key).copied().unwrap_or(0);
            if occurrences > 1 {
                return Err(invalid_query(format!("Column name {name} is ambiguous")));
            }
            if occurrences == 0 && scope.source_generated.contains(&key) {
                return Err(invalid_query(format!("Unrecognized name: {name}")));
            }
            if aliases_hidden
                && occurrences == 0
                && (scope.written.contains_key(&key) || scope.generated.contains(&key))
            {
                return Err(invalid_query(format!("Unrecognized name: {name}")));
            }
            i += 1;
        }
        Ok(())
    }

    pub(crate) fn ambiguous_field(
        &mut self,
        alias_columns: &IndexMap<String, IndexMap<String, i32>>,
        alias: &str,
        dot: i32,
        end: i32,
    ) -> Res<bool> {
        let field = self.next_significant(dot + 1, end);
        let columns = alias_columns.get(alias);
        let Some(columns) = columns else {
            return Ok(false);
        };
        if field < 0 || !is_name(&self.tokens[field as usize]) {
            return Ok(false);
        }
        let name = self.tokens[field as usize].identifier_text().to_string();
        if columns.get(&jlower(&name)).copied().unwrap_or(0) > 1 {
            let before = self.significant_before(dot);
            return Err(invalid_query(format!(
                "Name {name} is ambiguous inside {}",
                self.tokens[before as usize].identifier_text()
            )));
        }
        Ok(true)
    }

    pub(crate) fn validate_group_by_references(
        &mut self,
        range: &ReferenceRange,
        scope: &ReferenceScope,
        depth: i32,
    ) -> Res<()> {
        for item in self.top_level_ranges(range.start, range.end, depth)? {
            let item_tokens = self.significant_2(item[0], item[1]);
            let alias = if item_tokens.len() == 1 && is_name(&item_tokens[0]) {
                Some(item_tokens[0].identifier_text().to_string())
            } else {
                None
            };
            if let Some(alias) = &alias
                && scope.written.get(&jlower(alias)).copied().unwrap_or(0) == 1
            {
                continue;
            }
            self.validate_reference_names(item[0], item[1], false, scope, &IndexSet::new())?;
        }
        Ok(())
    }

    pub(crate) fn reference_ranges(
        &mut self,
        select: i32,
        items: &[Vec<i32>],
        depth: i32,
        end: i32,
    ) -> Res<Vec<ReferenceRange>> {
        let mut ranges = Vec::new();
        for item in items {
            if !self.expands_star(item) {
                ranges.push(ReferenceRange {
                    start: item[0],
                    end: item[1],
                    aliases_hidden: false,
                    group_by: false,
                });
            }
        }
        let last = items[items.len() - 1][1];
        let where_ = self.struct_star_clause_start(last, end, depth, "WHERE")?;
        if where_ >= 0 {
            let where_end = self.clause_end(where_ + 1, depth)?.min(end);
            ranges.push(ReferenceRange {
                start: where_ + 1,
                end: where_end,
                aliases_hidden: true,
                group_by: false,
            });
        }
        for keyword in ["GROUP", "WINDOW"] {
            let clause = self.struct_star_clause_start(last, end, depth, keyword)?;
            if clause < 0 {
                continue;
            }
            let mut start = clause + 1;
            if self.tokens[clause as usize].is_keyword("GROUP") {
                let by = self.next_significant(start, self.tokens.len() as i32);
                if by < 0 || !self.tokens[by as usize].is_keyword("BY") {
                    continue;
                }
                start = by + 1;
            }
            let clause_end = self.clause_end(start, depth)?.min(end);
            ranges.push(ReferenceRange {
                start,
                end: clause_end,
                aliases_hidden: false,
                group_by: self.tokens[clause as usize].is_keyword("GROUP"),
            });
        }
        let from = self.names_from_clause(select, depth)?;
        if from >= 0 {
            let from_end = self.struct_star_from_end(from, end, depth)?;
            for i in from..from_end {
                if self.parenthesis_depth(i)? != depth || !self.tokens[i as usize].is_keyword("ON")
                {
                    continue;
                }
                let mut on_end = i + 1;
                while on_end < from_end {
                    let t = self.tokens[on_end as usize].clone();
                    if self.parenthesis_depth(on_end)? == depth
                        && t.kind == Kind::Ident
                        && (t.is_keyword("JOIN")
                            || t.is_keyword("INNER")
                            || t.is_keyword("LEFT")
                            || t.is_keyword("RIGHT")
                            || t.is_keyword("FULL")
                            || t.is_keyword("CROSS")
                            || t.is_keyword("ON")
                            || CLAUSE_END_KEYWORDS.contains(t.upper().as_str()))
                    {
                        break;
                    }
                    on_end += 1;
                }
                ranges.push(ReferenceRange {
                    start: i + 1,
                    end: on_end,
                    aliases_hidden: true,
                    group_by: false,
                });
            }
        }
        Ok(ranges)
    }

    pub(crate) fn implicit_alias_tokens(&mut self, items: &[Vec<i32>]) -> IndexSet<i32> {
        let mut aliases = IndexSet::new();
        for item in items {
            if self.expands_star(item) || self.top_level_as(item[0], item[1]) >= 0 {
                continue;
            }
            let alias = self.implicit_select_alias(item[0], item[1]);
            if alias >= 0 {
                aliases.insert(alias);
            }
        }
        aliases
    }

    pub(crate) fn is_reference_name(
        &mut self,
        index: i32,
        end: i32,
        implicit_aliases: &IndexSet<i32>,
    ) -> bool {
        let token = self.tokens[index as usize].clone();
        if !is_name(&token) || is_order_modifier(&token) {
            return false;
        }
        let next = self.next_significant(index + 1, end);
        if next >= 0 && self.tokens[next as usize].is_punct("(") {
            return false;
        }
        let before = self.significant_before(index);
        if before >= 0 && self.tokens[before as usize].is_keyword("AS") {
            return false;
        }
        self.is_preceded_by_dot(index) || !implicit_aliases.contains(&index)
    }

    pub(crate) fn source_generated_names(&mut self, select: i32) -> Res<IndexSet<String>> {
        let depth = self.parenthesis_depth(select)?;
        if self.pivot_in_from(select, depth)? {
            if let Some(unpivot) = self.unpivot_star_columns(select)? {
                return Ok(generated_names(&star_column_names(&unpivot)));
            }
            let pivot = self.pivot_output_names(select)?;
            return Ok(match pivot {
                None => IndexSet::new(),
                Some(pivot) => generated_names(&pivot),
            });
        }
        let from = self.names_from_clause(select, depth)?;
        if from < 0 {
            return Ok(IndexSet::new());
        }
        let mut generated = IndexSet::new();
        for source in self.projection_sources(from, depth)? {
            if source.direct_table {
                continue;
            }
            if let Some(columns) = self.source_written_columns(&source, select)? {
                generated.extend(generated_names(&columns));
            }
        }
        Ok(generated)
    }

    pub(crate) fn source_alias_column_counts(
        &mut self,
        select: i32,
        depth: i32,
    ) -> Res<IndexMap<String, IndexMap<String, i32>>> {
        let from = self.names_from_clause(select, depth)?;
        if from < 0 || self.pivot_in_from(select, depth)? {
            return Ok(IndexMap::new());
        }
        let mut aliases = IndexMap::new();
        for source in self.projection_sources(from, depth)? {
            let Some(alias) = &source.alias else {
                continue;
            };
            if let Some(columns) = self.source_written_columns(&source, select)? {
                aliases.insert(jlower(alias), name_counts(&columns));
            }
        }
        Ok(aliases)
    }

    pub(crate) fn inside_over_clause(&mut self, index: i32) -> bool {
        let mut position = index;
        loop {
            let open = self.enclosing_parenthesis(position);
            if open < 0 {
                return false;
            }
            let before = self.significant_before(open);
            if before >= 0 && self.tokens[before as usize].is_keyword("OVER") {
                return true;
            }
            position = open;
        }
    }

    pub(crate) fn validate_window_references(&mut self) -> Res<()> {
        for over in 0..self.tokens.len() as i32 {
            if !self.tokens[over as usize].is_keyword("OVER") || self.is_preceded_by_dot(over) {
                continue;
            }
            let open = self.next_significant(over + 1, self.tokens.len() as i32);
            if open < 0 || !self.tokens[open as usize].is_punct("(") {
                continue;
            }
            let close = self.matching_paren(open)?;
            let enclosing = self.enclosing_select(over)?;
            if close < 0 || enclosing < 0 {
                continue;
            }
            let depth = self.parenthesis_depth(enclosing)?;
            let aliases_visible = self.inside_select_alias_clause(over, depth)?;
            let select = if aliases_visible {
                self.first_select_at_depth(over, depth)?
            } else {
                enclosing
            };
            if select < 0 {
                continue;
            }
            let Some(sources) = self.source_column_counts(select)? else {
                continue;
            };
            let written = if aliases_visible {
                self.written_output_counts(select)?
            } else {
                IndexMap::new()
            };
            for i in open + 1..close {
                if self.is_preceded_by_dot(i) || self.inside_nested_query(i, select) {
                    continue;
                }
                let next = self.next_significant(i + 1, close);
                if next >= 0 && self.tokens[next as usize].is_punct(".") {
                    continue;
                }
                if !self.is_reference_name(i, close, &IndexSet::new()) {
                    continue;
                }
                let token = self.tokens[i as usize].clone();
                let key = jlower(token.identifier_text());
                let aliases = written.get(&key).copied().unwrap_or(0);
                if aliases > 0 {
                    if aliases > 1 {
                        return Err(invalid_query(format!(
                            "Column name {} is ambiguous",
                            token.identifier_text()
                        )));
                    }
                    continue;
                }
                if sources.get(&key).copied().unwrap_or(0) > 1 {
                    return Err(invalid_query(format!(
                        "Column name {} is ambiguous",
                        token.identifier_text()
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn inside_select_alias_clause(&mut self, index: i32, depth: i32) -> Res<bool> {
        let mut i = index - 1;
        while i >= 0 {
            if self.parenthesis_depth(i)? != depth || self.tokens[i as usize].kind != Kind::Ident {
                i -= 1;
                continue;
            }
            let t = &self.tokens[i as usize];
            if t.is_keyword("ORDER") || t.is_keyword("HAVING") || t.is_keyword("QUALIFY") {
                return Ok(true);
            }
            if CLAUSE_END_KEYWORDS.contains(t.upper().as_str()) {
                return Ok(false);
            }
            i -= 1;
        }
        Ok(false)
    }

    pub(crate) fn written_output_counts(&mut self, select: i32) -> Res<IndexMap<String, i32>> {
        let Some(items) = self.select_items(select) else {
            return Ok(IndexMap::new());
        };
        let names = self.ordered_written_output_names(select, Some(&items[..]))?;
        match names {
            None => self.written_output_name_counts(select, &items),
            Some(names) => Ok(name_counts(&names)),
        }
    }

    pub(crate) fn validate_select_name_ambiguity(&mut self) -> Res<()> {
        for clause in (0..self.tokens.len() as i32).rev() {
            let order = self.tokens[clause as usize].is_keyword("ORDER");
            let group = self.tokens[clause as usize].is_keyword("GROUP");
            let having = self.tokens[clause as usize].is_keyword("HAVING");
            let qualify = self.tokens[clause as usize].is_keyword("QUALIFY");
            if (!order && !group && !having && !qualify) || self.is_preceded_by_dot(clause) {
                continue;
            }
            let depth = self.parenthesis_depth(clause)?;
            if order && self.inside_over_clause(clause) {
                continue;
            }
            let select = self.first_select_at_depth(clause, depth)?;
            if select < 0 {
                continue;
            }
            let select_depth = self.parenthesis_depth(select)?;
            if self.leaves_depth(select, clause, select_depth)? {
                continue;
            }
            let Some(items) = self.select_items(select) else {
                continue;
            };
            let written_names = self.ordered_written_output_names(select, Some(&items[..]))?;
            let written = match &written_names {
                None => self.written_output_name_counts(select, &items)?,
                Some(names) => name_counts(names),
            };
            let generated = match &written_names {
                None => IndexSet::new(),
                Some(names) => generated_names(names),
            };
            let sources = self.source_column_counts(select)?;
            let mut start = clause + 1;
            if order || group {
                let by = self.next_significant(start, self.tokens.len() as i32);
                if by < 0 || !self.tokens[by as usize].is_keyword("BY") {
                    continue;
                }
                start = by + 1;
            }
            let clause_end = self.clause_end(start, depth)?;
            for range in self.top_level_ranges(start, clause_end, depth)? {
                for i in range[0]..range[1] {
                    if self.inside_nested_query(i, select) || !self.is_bare_order_name(i, range[1])
                    {
                        continue;
                    }
                    let name = self.tokens[i as usize].identifier_text().to_string();
                    let key = jlower(&name);
                    let aliases = written.get(&key).copied().unwrap_or(0);
                    let ambiguous = aliases > 1
                        || aliases == 0
                            && sources
                                .as_ref()
                                .is_some_and(|s| s.get(&key).copied().unwrap_or(0) > 1);
                    if ambiguous {
                        if group {
                            if self.significant_2(range[0], range[1]).len() != 1 {
                                continue;
                            }
                            if aliases > 1 {
                                return Err(invalid_query(format!(
                                    "Name {name} in GROUP BY clause is ambiguous; it may refer to multiple columns in the SELECT-list"
                                )));
                            }
                        }
                        return Err(invalid_query(format!("Column name {name} is ambiguous")));
                    }
                    if aliases == 0
                        && sources.as_ref().is_some_and(|s| !s.contains_key(&key))
                        && generated.contains(&key)
                    {
                        return Err(invalid_query(format!("Unrecognized name: {name}")));
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn first_select_at_depth(&mut self, before: i32, depth: i32) -> Res<i32> {
        let mut first = -1;
        let mut i = before - 1;
        while i >= 0 {
            if self.parenthesis_depth(i)? < depth {
                break;
            }
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_keyword("SELECT") {
                first = i;
            }
            i -= 1;
        }
        Ok(first)
    }

    pub(crate) fn source_column_counts(
        &mut self,
        select: i32,
    ) -> Res<Option<IndexMap<String, i32>>> {
        let depth = self.parenthesis_depth(select)?;
        if self.pivot_in_from(select, depth)? {
            if let Some(unpivot) = self.unpivot_star_columns(select)? {
                return Ok(Some(name_counts(&star_column_names(&unpivot))));
            }
            let pivot = self.pivot_output_names(select)?;
            return Ok(pivot.map(|pivot| name_counts(&pivot)));
        }
        let from = self.names_from_clause(select, depth)?;
        if from < 0 {
            return Ok(Some(IndexMap::new()));
        }
        let sources = self.projection_sources(from, depth)?;
        let mut counts: IndexMap<String, i32> = IndexMap::new();
        for source in &sources {
            let Some(columns) = self.source_written_columns(source, select)? else {
                return Ok(None);
            };
            for column in &columns {
                *counts.entry(jlower(column)).or_insert(0) += 1;
            }
        }
        for source in &sources {
            for merged in self.using_columns_after_source(source, depth)? {
                counts.insert(jlower(&merged), 1);
            }
        }
        Ok(Some(counts))
    }

    pub(crate) fn pivot_in_from(&mut self, select: i32, depth: i32) -> Res<bool> {
        let from = self.names_from_clause(select, depth)?;
        if from < 0 {
            return Ok(false);
        }
        let query_end = self.struct_star_query_end(select)?;
        let from_end = self.struct_star_from_end(from, query_end, depth)?;
        for i in from..from_end {
            if self.parenthesis_depth(i)? == depth
                && (self.tokens[i as usize].is_keyword("PIVOT")
                    || self.tokens[i as usize].is_keyword("UNPIVOT"))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn names_from_clause(&mut self, select: i32, depth: i32) -> Res<i32> {
        let mut i = select + 1;
        while i < self.tokens.len() as i32 {
            let current_depth = self.parenthesis_depth(i)?;
            if current_depth < depth {
                break;
            }
            if current_depth == depth && self.is_from_clause(i) {
                return Ok(i);
            }
            if current_depth == depth
                && self.tokens[i as usize].kind == Kind::Ident
                && CLAUSE_END_KEYWORDS.contains(self.tokens[i as usize].upper().as_str())
                && !self.follows_star(i)
            {
                break;
            }
            i += 1;
        }
        Ok(-1)
    }
}

pub(crate) fn name_counts(names: &[String]) -> IndexMap<String, i32> {
    let mut counts: IndexMap<String, i32> = IndexMap::new();
    for name in names {
        *counts.entry(jlower(name)).or_insert(0) += 1;
    }
    counts
}

pub(crate) fn generated_names(written: &[String]) -> IndexSet<String> {
    let mut written_names: IndexSet<String> = IndexSet::new();
    for name in written {
        written_names.insert(jlower(name));
    }
    let mut generated = IndexSet::new();
    for name in big_query_output_names(written) {
        if !written_names.contains(&jlower(&name)) {
            generated.insert(jlower(&name));
        }
    }
    generated
}

pub(crate) fn duplicate_names(names: Option<&[String]>) -> Vec<String> {
    let Some(names) = names else {
        return Vec::new();
    };
    let mut duplicates = Vec::new();
    let mut seen: IndexSet<String> = IndexSet::new();
    for name in names {
        if !seen.insert(jlower(name)) {
            duplicates.push(name.clone());
        }
    }
    duplicates
}

impl<'a> Translator<'a> {
    pub(crate) fn written_output_name_counts(
        &mut self,
        select: i32,
        items: &[Vec<i32>],
    ) -> Res<IndexMap<String, i32>> {
        let mut counts: IndexMap<String, i32> = IndexMap::new();
        for item in items {
            if self.expands_star(item) {
                let Some(fields) = self.star_item_field_list(select, item)? else {
                    continue;
                };
                for field in &fields {
                    *counts.entry(jlower(field)).or_insert(0) += 1;
                }
                continue;
            }
            if let Some(name) = self.output_name_text(item[0], item[1]) {
                *counts.entry(jlower(&name)).or_insert(0) += 1;
            }
        }
        Ok(counts)
    }

    pub(crate) fn top_level_output_names(&mut self) -> Res<Option<Vec<String>>> {
        let select = self.first_top_level_select();
        if select < 0 {
            return Ok(None);
        }
        let items = self.select_items(select);
        self.ordered_written_output_names(select, items.as_deref())
    }

    pub(crate) fn ordered_written_output_names(
        &mut self,
        select: i32,
        items: Option<&[Vec<i32>]>,
    ) -> Res<Option<Vec<String>>> {
        let Some(items) = items else {
            return Ok(None);
        };
        if !self.written_name_scopes.insert(select) {
            return Ok(None);
        }
        // Java removes the scope in a finally block, so it is removed on the error path too.
        let mut collect = || -> Res<Option<Vec<String>>> {
            let mut names = Vec::new();
            for item in items {
                if self.expands_star(item) {
                    let Some(fields) = self.star_item_field_list(select, item)? else {
                        return Ok(None);
                    };
                    names.extend(fields);
                    continue;
                }
                let Some(name) = self.output_name_text(item[0], item[1]) else {
                    return Ok(None);
                };
                names.push(name);
            }
            Ok(Some(names))
        };
        let result = collect();
        self.written_name_scopes.shift_remove(&select);
        result
    }

    pub(crate) fn positional_output_names_applied(&mut self) -> bool {
        let select = self.next_significant(0, self.tokens.len() as i32);
        if select < 0 || !self.tokens[select as usize].is_keyword("SELECT") {
            return false;
        }
        let mut first = select + 1;
        while first < self.tokens.len() as i32 && self.tokens[first as usize].kind == Kind::Space {
            first += 1;
        }
        first < self.tokens.len() as i32
            && self.tokens[first as usize].kind == Kind::Raw
            && self.tokens[first as usize].text.starts_with("#1")
    }

    pub(crate) fn name_nested_duplicate_outputs(&mut self) -> Res<()> {
        let mut selects = Vec::new();
        for i in 0..self.tokens.len() as i32 {
            if self.tokens[i as usize].is_keyword("SELECT") && self.parenthesis_depth(i)? > 0 {
                selects.push(i);
            }
        }
        for index in (0..selects.len()).rev() {
            let select = selects[index];
            if self.select_follows_set_operator(select) {
                continue;
            }
            let Some(items) = self.select_items(select) else {
                continue;
            };
            let Some(written) = self.ordered_written_output_names(select, Some(&items[..]))? else {
                continue;
            };
            let names = big_query_output_names(&written);
            if names == duck_output_names(&written) {
                continue;
            }
            let end = self.struct_star_query_end(select)?;
            let mut wrapped = Vec::new();
            wrapped.extend(Lexer::new("SELECT ").tokenize()?);
            for (column, name) in names.iter().enumerate() {
                if column > 0 {
                    wrapped.extend(comma_separator());
                }
                wrapped.extend(positional_column(column as i32 + 1, name));
            }
            wrapped.extend(Lexer::new(" FROM (").tokenize()?);
            wrapped.extend(self.tokens[select as usize..end as usize].iter().cloned());
            let alias = self.struct_star_name("_floci_names");
            wrapped.extend(Lexer::new(&format!(") AS `{alias}`")).tokenize()?);
            self.tokens.splice(select as usize..end as usize, wrapped);
        }
        Ok(())
    }

    pub(crate) fn wrap_duplicate_output_names(&mut self) -> Res<()> {
        if self.top_level_output_names.is_none()
            || self.output_names_handled
            || self.positional_output_names_applied()
        {
            return Ok(());
        }
        let top = self.top_level_output_names.clone().expect("checked above");
        let names = big_query_output_names(&top);
        if names == duck_output_names(&top) {
            return Ok(());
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
        wrapped.extend(self.tokens.iter().cloned());
        let alias = self.struct_star_name("_floci_names");
        wrapped.extend(Lexer::new(&format!(") AS `{alias}`")).tokenize()?);
        self.tokens = wrapped;
        Ok(())
    }

    pub(crate) fn star_item_field_list(
        &mut self,
        select: i32,
        item: &[i32],
    ) -> Res<Option<Vec<String>>> {
        let Some(fields) = self.star_source_written_columns(select, item)? else {
            return Ok(None);
        };
        let star = self.projection_star_index(item);
        let clause = self.next_significant(star + 1, item[1]);
        if clause < 0 || !self.tokens[clause as usize].is_keyword("EXCEPT") {
            return Ok(Some(fields));
        }
        let open = self.next_significant(clause + 1, item[1]);
        if open < 0 || !self.tokens[open as usize].is_punct("(") {
            return Ok(Some(fields));
        }
        let close = self.matching_paren(open)?;
        if close < 0 {
            return Ok(None);
        }
        let mut excluded: IndexSet<String> = IndexSet::new();
        for token in self.significant_2(open + 1, close) {
            if token.kind == Kind::Ident || token.kind == Kind::Qident {
                excluded.insert(jlower(token.identifier_text()));
            }
        }
        let mut remaining = Vec::with_capacity(fields.len());
        for field in fields {
            if !excluded.contains(&jlower(&field)) {
                remaining.push(field);
            }
        }
        Ok(Some(remaining))
    }

    pub(crate) fn star_source_written_columns(
        &mut self,
        select: i32,
        item: &[i32],
    ) -> Res<Option<Vec<String>>> {
        let star = self.projection_star_index(item);
        if star < 0 {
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
            let operand = self.star_operand_start(last)?;
            let struct_fields = self.operand_fields(select, operand, dot)?;
            return Ok(struct_fields.map(|fields| fields.into_iter().collect()));
        }
        if last >= 0 && dot >= 0 && self.tokens[dot as usize].is_punct(".") {
            if let Some(qualified) = self.qualified_star_written_columns(select, star)? {
                return Ok(Some(qualified));
            }
            let operand = self.star_operand_start(last)?;
            let struct_fields = self.operand_fields(select, operand, dot)?;
            return Ok(struct_fields.map(|fields| fields.into_iter().collect()));
        }
        self.unqualified_star_written_columns(select, star)
    }

    pub(crate) fn qualified_star_written_columns(
        &mut self,
        select: i32,
        star: i32,
    ) -> Res<Option<Vec<String>>> {
        let depth = self.parenthesis_depth(select)?;
        if self.pivot_in_from(select, depth)? {
            return Ok(None);
        }
        let sources = self.projection_sources_for_star(star)?;
        if sources.len() == 1 {
            self.source_written_columns(&sources[0], select)
        } else {
            Ok(None)
        }
    }

    pub(crate) fn unqualified_star_written_columns(
        &mut self,
        select: i32,
        star: i32,
    ) -> Res<Option<Vec<String>>> {
        let depth = self.parenthesis_depth(select)?;
        if let Some(unpivot) = self.unpivot_star_columns(select)? {
            return Ok(Some(star_column_names(&unpivot)));
        }
        if self.pivot_in_from(select, depth)? {
            return self.pivot_output_names(select);
        }
        if self.has_using_clause(select)? {
            return if self.using_only_joins(select, depth)? {
                self.using_star_columns_2(select, star)
            } else {
                Ok(None)
            };
        }
        let sources = self.projection_sources_for_star(star)?;
        let mut columns = Vec::new();
        for source in &sources {
            let Some(source_columns) = self.source_written_columns(source, select)? else {
                return Ok(None);
            };
            columns.extend(source_columns);
        }
        Ok(if columns.is_empty() {
            None
        } else {
            Some(columns)
        })
    }

    pub(crate) fn source_written_columns(
        &mut self,
        source: &ProjectionSource,
        position: i32,
    ) -> Res<Option<Vec<String>>> {
        if source.direct_table {
            if source.wildcard_table {
                return Ok(None);
            }
            let reference = self.projection_source_table(source.start_token)?;
            return Ok(match reference {
                None => None,
                Some(reference) => self.table_written_columns(&reference),
            });
        }
        let name = self.tokens[source.start_token as usize].clone();
        if is_name(&name) {
            let select = self.cte_select(name.identifier_text(), position)?;
            if select < 0 {
                return Ok(None);
            }
            let items = self.select_items(select);
            return self.ordered_written_output_names(select, items.as_deref());
        }
        let inner = self.next_significant(source.start_token + 1, self.tokens.len() as i32);
        if inner >= 0 && self.tokens[inner as usize].is_keyword("SELECT") {
            let items = self.select_items(inner);
            return self.ordered_written_output_names(inner, items.as_deref());
        }
        Ok(None)
    }

    pub(crate) fn table_written_columns(&mut self, reference: &TableRef) -> Option<Vec<String>> {
        if let Some(fields) = (self.fields_of)(reference) {
            let mut names = Vec::with_capacity(fields.len());
            for field in &fields {
                names.push(field.name.clone().unwrap_or_default());
            }
            return Some(names);
        }
        let columns = (self.columns_of)(reference);
        columns.map(|columns| columns.into_iter().collect())
    }
}

pub(crate) fn big_query_output_names(written: &[String]) -> Vec<String> {
    let mut taken: IndexSet<String> = IndexSet::new();
    for name in written {
        taken.insert(jlower(name));
    }
    let mut claimed: IndexSet<String> = IndexSet::new();
    let mut names = Vec::with_capacity(written.len());
    for name in written {
        if claimed.insert(jlower(name)) {
            names.push(name.clone());
            continue;
        }
        let suffixed = suffixed_name(name, &mut taken);
        claimed.insert(jlower(&suffixed));
        names.push(suffixed);
    }
    names
}

pub(crate) fn duck_output_names(written: &[String]) -> Vec<String> {
    let mut used: IndexSet<String> = IndexSet::new();
    let mut names = Vec::with_capacity(written.len());
    for name in written {
        names.push(if used.insert(jlower(name)) {
            name.clone()
        } else {
            suffixed_name(name, &mut used)
        });
    }
    names
}

pub(crate) fn source_path(expression: &[Tok]) -> Option<String> {
    if expression.len() != 3
        || !is_name(&expression[0])
        || !expression[1].is_punct(".")
        || !is_name(&expression[2])
    {
        return None;
    }
    Some(format!(
        "{}.{}",
        jlower(expression[0].identifier_text()),
        jlower(expression[2].identifier_text())
    ))
}

pub(crate) fn selected_column(
    item_columns: &[ItemColumn],
    qualifier: &str,
    column: &str,
) -> Option<String> {
    let path = format!("{}.{}", jlower(qualifier), jlower(column));
    let mut name: Option<String> = None;
    for item in item_columns {
        if item.path != path {
            continue;
        }
        if name.is_some() {
            return None;
        }
        name = Some(item.name.clone());
    }
    name
}

pub(crate) fn starts_query(token: &Tok) -> bool {
    if token.is_keyword("SELECT") || token.is_keyword("WITH") {
        return true;
    }
    if token.kind != Kind::Raw {
        return false;
    }
    let text = jupper(jstrip(&token.text));
    text.starts_with("SELECT") || text.starts_with("WITH")
}

pub(crate) fn is_order_modifier(token: &Tok) -> bool {
    token.kind == Kind::Ident && SORT_MODIFIERS.contains(token.upper().as_str())
}

#[derive(Debug, Clone)]
pub(crate) struct OrderRewrite {
    pub(crate) removed: i32,
}

impl<'a> Translator<'a> {
    pub(crate) fn struct_star_name(&mut self, name: &str) -> String {
        if self.struct_star_taken_names.insert(jlower(name)) {
            name.to_string()
        } else {
            suffixed_name(name, &mut self.struct_star_taken_names)
        }
    }

    pub(crate) fn reserve_struct_star_names(&mut self, start: i32, end: i32) {
        self.struct_star_taken_names.clear();
        for token in &self.tokens[start as usize..end as usize] {
            if is_name(token) {
                self.struct_star_taken_names
                    .insert(jlower(token.identifier_text()));
            }
        }
    }

    pub(crate) fn replace_targets(&mut self, open: i32, close: i32) -> IndexSet<String> {
        let mut names = IndexSet::new();
        for name in self.replace_target_names(open, close) {
            names.insert(jlower(&name));
        }
        names
    }

    pub(crate) fn replace_target_names(&mut self, open: i32, close: i32) -> Vec<String> {
        let mut names = Vec::new();
        if open < 0 {
            return names;
        }
        let mut depth = 0;
        for i in open + 1..close {
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(") || token.is_punct("[") {
                depth += 1;
                continue;
            }
            if token.is_punct(")") || token.is_punct("]") {
                depth -= 1;
                continue;
            }
            if depth != 0 || !token.is_keyword("AS") {
                continue;
            }
            let name = self.next_significant(i + 1, close);
            if name >= 0 && is_name(&self.tokens[name as usize]) {
                names.push(self.tokens[name as usize].identifier_text().to_string());
            }
        }
        names
    }

    pub(crate) fn item_columns(
        &mut self,
        items: &[Vec<i32>],
        inner_names: &[Option<String>],
        target_item: i32,
        exclude: i32,
    ) -> Vec<ItemColumn> {
        let mut columns = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let index = index as i32;
            let name = &inner_names[index as usize];
            let Some(name) = name
                .as_ref()
                .filter(|_| index != target_item && index != exclude)
            else {
                continue;
            };
            let as_ = self.top_level_as(item[0], item[1]);
            let alias = if as_ >= 0 {
                as_
            } else {
                self.implicit_select_alias(item[0], item[1])
            };
            let significant = self.significant_2(item[0], if alias >= 0 { alias } else { item[1] });
            if let Some(path) = source_path(&significant) {
                columns.push(ItemColumn {
                    path,
                    name: name.clone(),
                });
            }
        }
        columns
    }

    pub(crate) fn bare_source_reference(
        &mut self,
        sources: &StructStarSources,
        name: &str,
        source_references: &mut IndexMap<String, SourceReference>,
    ) -> Option<String> {
        let key = jlower(name);
        if let Some(merged) = sources.using_sources.get(&key)
            && merged.len() > 1
        {
            return Some(self.merged_source_reference(merged, name, source_references));
        }
        let mut qualifier: Option<&String> = None;
        for (alias, columns) in &sources.columns_by_alias {
            if !columns.contains(&key) {
                continue;
            }
            if qualifier.is_some() {
                return None;
            }
            qualifier = Some(alias);
        }
        qualifier.map(|qualifier| self.source_reference(qualifier, name, source_references))
    }

    pub(crate) fn source_reference(
        &mut self,
        qualifier: &str,
        column: &str,
        source_references: &mut IndexMap<String, SourceReference>,
    ) -> String {
        let key = format!("{}.{}", jlower(qualifier), jlower(column));
        if let Some(reference) = source_references.get(&key) {
            return reference.alias.clone();
        }
        let reference = SourceReference {
            qualifier: qualifier.to_string(),
            column: column.to_string(),
            alias: self.next_source_alias(source_references),
            expression: None,
        };
        let alias = reference.alias.clone();
        source_references.insert(key, reference);
        alias
    }

    pub(crate) fn merged_source_reference(
        &mut self,
        participants: &[String],
        column: &str,
        source_references: &mut IndexMap<String, SourceReference>,
    ) -> String {
        let key = format!("using:{}", jlower(column));
        if let Some(reference) = source_references.get(&key) {
            return reference.alias.clone();
        }
        let expression = format!(
            "COALESCE({})",
            participants
                .iter()
                .map(|alias| format!("{}.{}", quote_ident(alias), quote_ident(column)))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let reference = SourceReference {
            qualifier: participants[0].clone(),
            column: column.to_string(),
            alias: self.next_source_alias(source_references),
            expression: Some(expression),
        };
        let alias = reference.alias.clone();
        source_references.insert(key, reference);
        alias
    }

    pub(crate) fn next_source_alias(
        &mut self,
        source_references: &IndexMap<String, SourceReference>,
    ) -> String {
        let mut index = source_references.len();
        loop {
            let alias = format!("_floci_source_{index}");
            index += 1;
            if self.struct_star_taken_names.insert(jlower(&alias)) {
                return alias;
            }
        }
    }

    pub(crate) fn whole_struct_reference(
        &mut self,
        target_start: i32,
        target_dot: i32,
        projections: &mut IndexMap<String, StructProjection>,
    ) -> String {
        let path = self.tokens[target_start as usize..target_dot as usize].to_vec();
        self.projection_for(&path, projections)
    }

    pub(crate) fn projection_for(
        &mut self,
        path: &[Tok],
        projections: &mut IndexMap<String, StructProjection>,
    ) -> String {
        let mut key = String::new();
        for token in path {
            if token.kind != Kind::Space {
                key.push_str(&jlower(token.identifier_text()));
                key.push(' ');
            }
        }
        if let Some(projection) = projections.get(&key) {
            return projection.alias.clone();
        }
        let mut index = projections.len();
        let alias = loop {
            let alias = format!("_floci_struct_{index}");
            index += 1;
            if self.struct_star_taken_names.insert(jlower(&alias)) {
                break alias;
            }
        };
        projections.insert(
            key,
            StructProjection {
                alias: alias.clone(),
                tokens: path.to_vec(),
            },
        );
        alias
    }

    pub(crate) fn nested_query_close(&mut self, open: i32, end: i32) -> Res<i32> {
        let next = self.next_non_space(open + 1, end);
        if next < 0 || !starts_query(&self.tokens[next as usize]) {
            return Ok(-1);
        }
        let close = self.matching_paren(open)?;
        Ok(if close < 0 || close >= end { -1 } else { close })
    }

    pub(crate) fn match_path(&mut self, start: i32, end: i32, path: &[Tok]) -> i32 {
        let mut position = start;
        for expected in path {
            position = self.next_significant(position, end);
            if position < 0 {
                return -1;
            }
            let actual = &self.tokens[position as usize];
            let matches = if expected.is_punct(".") {
                actual.is_punct(".")
            } else {
                is_name(actual)
                    && is_name(expected)
                    && equals_ignore_case(actual.identifier_text(), expected.identifier_text())
            };
            if !matches {
                return -1;
            }
            position += 1;
        }
        position
    }

    pub(crate) fn rewrite_struct_field_order_item(
        &mut self,
        start: i32,
        end: i32,
        target_start: i32,
        target_dot: i32,
        replaced_names: &IndexSet<String>,
        struct_projections: &mut IndexMap<String, StructProjection>,
    ) -> i32 {
        let first = self.next_significant(start, end);
        if first < 0 {
            return -1;
        }
        let path = self.significant_2(target_start, target_dot);
        let matched = self.match_path(first, end, &path);
        let dot = if matched < 0 {
            -1
        } else {
            self.next_significant(matched, end)
        };
        let field = if dot < 0 {
            -1
        } else {
            self.next_significant(dot + 1, end)
        };
        if field < 0
            || !self.tokens[dot as usize].is_punct(".")
            || !is_name(&self.tokens[field as usize])
        {
            return -1;
        }
        for token in self.significant_2(field + 1, end) {
            if !is_order_modifier(&token) {
                return -1;
            }
        }
        let name = self.tokens[field as usize].identifier_text().to_string();
        let replacement = if replaced_names.contains(&jlower(&name)) {
            let path = self.tokens[first as usize..(field + 1) as usize].to_vec();
            self.projection_for(&path, struct_projections)
        } else {
            name
        };
        self.tokens.drain(first as usize..field as usize);
        self.tokens[first as usize] = Token::raw(quote_ident(&replacement));
        field - first
    }

    pub(crate) fn order_names_star_output(
        &mut self,
        start: i32,
        end: i32,
        query_depth: i32,
        star_fields: Option<&IndexSet<String>>,
        excluded_names: &IndexSet<String>,
    ) -> Res<bool> {
        let Some(star_fields) = star_fields else {
            return Ok(false);
        };
        let mut order_start = -1;
        for i in start..end {
            if self.parenthesis_depth(i)? != query_depth
                || !self.tokens[i as usize].is_keyword("ORDER")
                || self.is_preceded_by_dot(i)
            {
                continue;
            }
            let by = self.next_significant(i + 1, end);
            if by >= 0 && self.tokens[by as usize].is_keyword("BY") {
                order_start = by + 1;
                break;
            }
        }
        if order_start < 0 {
            return Ok(false);
        }
        let mut order_end = end;
        for i in order_start..end {
            if self.parenthesis_depth(i)? == query_depth
                && !self.is_preceded_by_dot(i)
                && (self.tokens[i as usize].is_keyword("LIMIT")
                    || self.tokens[i as usize].is_keyword("OFFSET"))
            {
                order_end = i;
                break;
            }
        }
        for i in order_start..order_end {
            let token = self.tokens[i as usize].clone();
            if (token.kind != Kind::Ident && token.kind != Kind::Qident)
                || self.is_preceded_by_dot(i)
            {
                continue;
            }
            let next = self.next_significant(i + 1, order_end);
            if next >= 0 && self.tokens[next as usize].is_punct("(") {
                continue;
            }
            let name = jlower(token.identifier_text());
            if star_fields.contains(&name) && !excluded_names.contains(&name) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn rewrite_replaced_field_path_order_item(
        &mut self,
        start: i32,
        end: i32,
        replace_open: i32,
        replace_close: i32,
        target_start: i32,
        target_dot: i32,
        sources: &StructStarSources,
        item_columns: &[ItemColumn],
        source_references: &mut IndexMap<String, SourceReference>,
        struct_projections: &mut IndexMap<String, StructProjection>,
    ) -> Res<Option<OrderRewrite>> {
        if replace_open < 0 {
            return Ok(None);
        }
        let first = self.next_significant(start, end);
        if first < 0 || !is_name(&self.tokens[first as usize]) || self.is_preceded_by_dot(first) {
            return Ok(None);
        }
        let name = self.tokens[first as usize].identifier_text().to_string();
        let dot = self.next_significant(first + 1, end);
        let field = if dot < 0 {
            -1
        } else {
            self.next_significant(dot + 1, end)
        };
        if field < 0
            || !self.tokens[dot as usize].is_punct(".")
            || !is_name(&self.tokens[field as usize])
        {
            return Ok(None);
        }
        let path_end = self.path_end(field, end);
        for token in self.significant_2(path_end + 1, end) {
            if !is_order_modifier(&token) {
                return Ok(None);
            }
        }
        let Some(expression) = self.replace_expression_range(replace_open, replace_close, &name)
        else {
            return Ok(None);
        };
        if self.struct_star_aggregates(expression[0], expression[1])? {
            return Ok(None);
        }
        let rendered = self.struct_star_replacement_range(
            expression[0],
            expression[1],
            target_start,
            target_dot,
            sources,
            item_columns,
            source_references,
            struct_projections,
            false,
        )?;
        let mut replacement = Vec::new();
        replacement.extend(Lexer::new("(").tokenize()?);
        replacement.extend(without_trailing_space(&rendered));
        replacement.extend(Lexer::new(")").tokenize()?);
        replacement.extend(
            self.tokens[dot as usize..(path_end + 1) as usize]
                .iter()
                .cloned(),
        );
        let removed = path_end + 1 - first - replacement.len() as i32;
        self.tokens
            .splice(first as usize..(path_end + 1) as usize, replacement);
        Ok(Some(OrderRewrite { removed }))
    }

    pub(crate) fn replace_expression_range(
        &mut self,
        open: i32,
        close: i32,
        name: &str,
    ) -> Option<Vec<i32>> {
        for range in self.replace_entry_ranges(open + 1, close) {
            let as_ = self.top_level_as(range[0], range[1]);
            if as_ >= 0 {
                let alias = self.next_significant(as_ + 1, range[1]);
                if alias >= 0
                    && is_name(&self.tokens[alias as usize])
                    && equals_ignore_case(self.tokens[alias as usize].identifier_text(), name)
                {
                    return Some(vec![range[0], as_]);
                }
            }
        }
        None
    }

    pub(crate) fn replace_entry_ranges(&mut self, start: i32, close: i32) -> Vec<Vec<i32>> {
        let mut ranges = Vec::new();
        let mut parens = 0;
        let mut brackets = 0;
        let mut braces = 0;
        let mut angles = 0;
        let mut entry_start = start;
        for i in start..=close {
            let mut boundary = i == close;
            if !boundary {
                let token = self.tokens[i as usize].clone();
                if token.is_punct("(") {
                    parens += 1;
                    continue;
                }
                if token.is_punct(")") {
                    parens -= 1;
                    continue;
                }
                if token.is_punct("[") {
                    brackets += 1;
                    continue;
                }
                if token.is_punct("]") {
                    brackets -= 1;
                    continue;
                }
                if token.is_punct("{") {
                    braces += 1;
                    continue;
                }
                if token.is_punct("}") {
                    braces -= 1;
                    continue;
                }
                if parens == 0 && brackets == 0 && braces == 0 {
                    if token.is_punct("<") && self.opens_type_arguments(i, angles) {
                        angles += 1;
                        continue;
                    }
                    if angles > 0 && token.is_punct(">") {
                        angles -= 1;
                        continue;
                    }
                    if angles > 0 && token.is_punct(">>") {
                        angles = 0.max(angles - 2);
                        continue;
                    }
                }
                boundary = parens == 0
                    && brackets == 0
                    && braces == 0
                    && angles == 0
                    && token.is_punct(",");
            }
            if !boundary {
                continue;
            }
            ranges.push(vec![entry_start, i]);
            entry_start = i + 1;
        }
        ranges
    }

    pub(crate) fn rewrite_renamed_output_references(
        &mut self,
        start: i32,
        end: i32,
        rename_targets: &IndexMap<String, String>,
    ) {
        if rename_targets.is_empty() {
            return;
        }
        for i in start..end {
            let token = self.tokens[i as usize].clone();
            if token.kind != Kind::Ident && token.kind != Kind::Qident {
                continue;
            }
            let Some(alias) = rename_targets.get(&jlower(token.identifier_text())) else {
                continue;
            };
            if self.is_preceded_by_dot(i) {
                continue;
            }
            let next = self.next_significant(i + 1, end);
            if next >= 0
                && (self.tokens[next as usize].is_punct(".")
                    || self.tokens[next as usize].is_punct("("))
            {
                continue;
            }
            self.tokens[i as usize] = Token::raw(quote_ident(alias));
        }
    }

    pub(crate) fn validate_replacement_names(
        &mut self,
        start: i32,
        end: i32,
        star_query: i32,
    ) -> Res<()> {
        for i in start..end {
            if !self.bare_outer_name(i, end, true)? || self.enclosing_query_select(i)? != star_query
            {
                continue;
            }
            let name = self.tokens[i as usize].identifier_text().to_string();
            self.validate_replacement_name(star_query, &name)?;
        }
        Ok(())
    }

    pub(crate) fn validate_replacement_name(&mut self, star_query: i32, name: &str) -> Res<()> {
        let owners = self.source_aliases_for(star_query, name)?;
        if owners.len() == 1 {
            return Ok(());
        }
        if owners.len() > 1 {
            if !self.has_using_clause(star_query)? {
                return Err(invalid_query(format!("Column name {name} is ambiguous")));
            }
            return Ok(());
        }
        let mut outer = self.parent_query_select(star_query)?;
        while outer >= 0 {
            let outer_owners = self.source_aliases_for(outer, name)?;
            if outer_owners.len() == 1 {
                return Ok(());
            }
            if outer_owners.len() > 1 {
                return Err(invalid_query(format!("Column name {name} is ambiguous")));
            }
            outer = self.parent_query_select(outer)?;
        }
        if self.enclosing_query_paren(star_query)? >= 0 {
            let statement_owners = self.statement_aliases_for(name)?;
            if statement_owners.len() == 1 {
                return Ok(());
            }
            if statement_owners.len() > 1 {
                return Err(invalid_query(format!("Column name {name} is ambiguous")));
            }
        }
        if self.query_sources_known(star_query)? {
            return Err(invalid_query(format!("Unrecognized name: {name}")));
        }
        Ok(())
    }

    pub(crate) fn source_aliases_for(&mut self, select: i32, name: &str) -> Res<Vec<String>> {
        let mut owners = Vec::new();
        for (alias, columns) in &self.query_sources(select)?.columns_by_alias {
            if columns.contains(&jlower(name)) {
                owners.push(alias.clone());
            }
        }
        Ok(owners)
    }

    pub(crate) fn query_sources_known(&mut self, select: i32) -> Res<bool> {
        Ok(self.query_sources(select)?.all_known)
    }

    pub(crate) fn statement_aliases_for(&mut self, name: &str) -> Res<Vec<String>> {
        let mut owners = Vec::new();
        let size = self.tokens.len() as i32;
        for (alias, columns) in &self.struct_star_sources(0, size, 0)?.columns_by_alias {
            if columns.contains(&jlower(name)) {
                owners.push(alias.clone());
            }
        }
        Ok(owners)
    }

    pub(crate) fn query_sources(&mut self, select: i32) -> Res<StructStarSources> {
        let end = self.query_end(select)?;
        let depth = self.parenthesis_depth(select)?;
        self.struct_star_sources(select + 1, end, depth)
    }

    pub(crate) fn has_using_clause(&mut self, select: i32) -> Res<bool> {
        let depth = self.parenthesis_depth(select)?;
        let end = self.query_end(select)?;
        for i in select + 1..end {
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_keyword("USING") {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn enclosing_query_select(&mut self, index: i32) -> Res<i32> {
        let open = self.enclosing_query_paren(index)?;
        Ok(if open < 0 {
            -1
        } else {
            self.next_significant(open + 1, self.tokens.len() as i32)
        })
    }

    pub(crate) fn enclosing_query_paren(&mut self, index: i32) -> Res<i32> {
        let mut i = index;
        while i >= 0 {
            if !self.tokens[i as usize].is_punct("(") || self.matching_paren(i)? < index {
                i -= 1;
                continue;
            }
            let next = self.next_significant(i + 1, self.tokens.len() as i32);
            if next >= 0
                && (self.tokens[next as usize].is_keyword("SELECT")
                    || self.tokens[next as usize].is_keyword("WITH"))
            {
                return Ok(i);
            }
            i -= 1;
        }
        Ok(-1)
    }

    pub(crate) fn parent_query_select(&mut self, select: i32) -> Res<i32> {
        let open = self.enclosing_query_paren(select)?;
        if open < 0 {
            Ok(-1)
        } else {
            self.enclosing_query_select(open - 1)
        }
    }

    pub(crate) fn query_end(&mut self, select: i32) -> Res<i32> {
        let mut i = select;
        while i >= 0 {
            if self.tokens[i as usize].is_punct("(") && self.matching_paren(i)? > select {
                return self.matching_paren(i);
            }
            i -= 1;
        }
        Ok(self.tokens.len() as i32)
    }

    pub(crate) fn unsupported_struct_star_exclusion(&mut self) -> TErr {
        invalid_query(
            "Dot-star with EXCEPT on a STRUCT expression is not supported by the floci BigQuery emulator yet.",
        )
    }

    pub(crate) fn dotted_struct_star_projection(
        &mut self,
        start: i32,
        end: i32,
        correlated_source: Option<&ProjectionSource>,
    ) -> Res<Option<String>> {
        let mut star = -1;
        for i in start..end {
            if self.tokens[i as usize].is_punct("*") {
                star = i;
                break;
            }
        }
        let dot = if star < 0 {
            -1
        } else {
            self.significant_before(star)
        };
        if star < 0 || dot < 0 || !self.tokens[dot as usize].is_punct(".") {
            return Ok(None);
        }
        let path_end = self.significant_before(dot);
        let path_start = self.star_operand_start(path_end)?;
        let start_depth = self.parenthesis_depth(start)?;
        let select = self.preceding_select(start, start_depth)?;
        if select >= 0 {
            self.validate_aggregate_star_operand(select, path_start, dot)?;
        }
        let mut dotted_path = false;
        let mut i = path_start;
        while i >= 0 && i <= path_end {
            dotted_path |= self.tokens[i as usize].is_punct(".");
            i += 1;
        }
        if path_start != self.next_significant(start, end) || !dotted_path {
            return Ok(None);
        }
        let mut exclusion: Option<String> = None;
        let mut replacement: Option<String> = None;
        let mut replacement_values: Vec<String> = Vec::new();
        let mut position = self.next_significant(star + 1, end);
        while position >= 0 && position < end {
            let open = self.next_significant(position + 1, end);
            if open < 0 || !self.tokens[open as usize].is_punct("(") {
                return Ok(None);
            }
            let close = self.matching_paren(open)?;
            if close < 0 {
                return Ok(None);
            }
            if self.tokens[position as usize].is_keyword("EXCEPT") && exclusion.is_none() {
                exclusion =
                    Some(self.star_exclusion_list_4(star, open, close, correlated_source)?);
            } else if self.tokens[position as usize].is_keyword("REPLACE") && replacement.is_none()
            {
                if self.enclosing_query_select(start)? < 0 {
                    return Ok(None);
                }
                let star_query = self.enclosing_query_select(start)?;
                self.validate_replacement_names(open + 1, close, star_query)?;
                let mut replacements = Vec::new();
                for item in self.replace_entry_ranges(open + 1, close) {
                    let as_ = self.top_level_as(item[0], item[1]);
                    let field = if as_ < 0 {
                        -1
                    } else {
                        self.next_significant(as_ + 1, item[1])
                    };
                    if field < 0 || !is_name(&self.tokens[field as usize]) {
                        return Err(invalid_query(
                            "Syntax error: Expected expression AS identifier in SELECT * REPLACE",
                        ));
                    }
                    let alias =
                        quote_ident(&format!("_floci_replace_{}", replacement_values.len()));
                    let value = self.render(item[0], as_)?;
                    replacement_values.push(format!("{} AS {alias}", jtrim(&value)));
                    replacements.push(format!(
                        "\"_floci_replacements\".{alias} AS {}",
                        quote_ident(self.tokens[field as usize].identifier_text())
                    ));
                }
                replacement = Some(format!(" REPLACE ({})", replacements.join(", ")));
            } else {
                return Ok(None);
            }
            position = self.next_significant(close + 1, end);
        }
        if exclusion.is_none() && replacement.is_none() {
            return Ok(None);
        }
        if let Some(replacement) = &replacement {
            let operand = self.render(path_start, path_end + 1)?;
            return Ok(Some(format!(
                "(SELECT struct_pack(*COLUMNS(\"_floci_struct_fields\".*{}{replacement})) FROM (SELECT {operand} AS \"_floci_operand\", {}) AS \"_floci_replacements\", LATERAL (SELECT unnest(\"_floci_replacements\".\"_floci_operand\")) AS \"_floci_struct_fields\")",
                exclusion.as_deref().unwrap_or(""),
                replacement_values.join(", ")
            )));
        }
        let operand = self.render(path_start, path_end + 1)?;
        Ok(Some(format!(
            "(SELECT struct_pack(*COLUMNS(*{}{})) FROM (SELECT unnest({operand})) AS \"_floci_struct_source\")",
            exclusion.as_deref().unwrap_or(""),
            replacement.as_deref().unwrap_or("")
        )))
    }

    pub(crate) fn expand_struct_stars(&mut self) -> Res<()> {
        let mut i = 0;
        while i < self.tokens.len() as i32 {
            if !self.tokens[i as usize].is_punct("*") {
                i += 1;
                continue;
            }
            let dot = self.significant_before(i);
            if dot < 0 || !self.tokens[dot as usize].is_punct(".") {
                i += 1;
                continue;
            }
            let last = self.significant_before(dot);
            if last < 0 {
                i += 1;
                continue;
            }
            let start = self.star_operand_start(last)?;
            let first = self.tokens[start as usize].clone();
            let bare_name = start == last
                && (first.kind == Kind::Ident || first.kind == Kind::Qident)
                && !first.identifier_text().contains('.');
            if bare_name {
                i += 1;
                continue;
            }
            let depth = self.parenthesis_depth(i)?;
            let select = self.preceding_select(i, depth)?;
            if select >= 0 {
                self.validate_aggregate_star_operand(select, start, dot)?;
            }
            let size = self.tokens.len() as i32;
            let after = self.next_significant(i + 1, size);
            let after_next = if after >= 0 {
                self.next_significant(after + 1, size)
            } else {
                -1
            };
            if after >= 0
                && (self.tokens[after as usize].is_keyword("EXCEPT")
                    || self.tokens[after as usize].is_keyword("REPLACE"))
                && after_next >= 0
                && self.tokens[after_next as usize].is_punct("(")
            {
                if self.tokens[after as usize].is_keyword("EXCEPT") {
                    return Err(self.unsupported_struct_star_exclusion());
                }
                return Err(invalid_query(format!(
                    "Dot-star with {} on a STRUCT expression is not supported by the floci BigQuery emulator yet.",
                    self.tokens[after as usize].upper()
                )));
            }
            let mut expansion = Vec::new();
            expansion.push(Token::raw("unnest"));
            expansion.push(Token::new(Kind::Punct, "(", Some("(".to_string())));
            expansion.extend(self.tokens[start as usize..dot as usize].iter().cloned());
            expansion.push(Token::new(Kind::Punct, ")", Some(")".to_string())));
            let len = expansion.len() as i32;
            self.tokens
                .splice(start as usize..(i + 1) as usize, expansion);
            i = start + len;
        }
        Ok(())
    }

    pub(crate) fn star_operand_start(&mut self, last: i32) -> Res<i32> {
        let t = self.tokens[last as usize].clone();
        let mut start = last;
        if t.is_punct(")") {
            start = self.opening_for(last, "(", ")")?;
            let name = self.significant_before(start);
            if name >= 0
                && self.tokens[name as usize].kind == Kind::Ident
                && !NON_ALIAS_KEYWORDS.contains(self.tokens[name as usize].upper().as_str())
            {
                start = name;
            }
        } else if t.is_punct("]") {
            let open = self.opening_for(last, "[", "]")?;
            let before = self.significant_before(open);
            if before >= 0 {
                let b = &self.tokens[before as usize];
                if b.is_punct(")")
                    || b.is_punct("]")
                    || b.kind == Kind::Ident
                    || b.kind == Kind::Qident
                {
                    return self.star_operand_start(before);
                }
            }
            return Ok(open);
        }
        let mut dot = self.significant_before(start);
        while dot >= 0 && self.tokens[dot as usize].is_punct(".") {
            let name = self.significant_before(dot);
            if name >= 0
                && (self.tokens[name as usize].is_punct(")")
                    || self.tokens[name as usize].is_punct("]"))
            {
                return self.star_operand_start(name);
            }
            if name < 0
                || !(self.tokens[name as usize].kind == Kind::Ident
                    || self.tokens[name as usize].kind == Kind::Qident)
            {
                break;
            }
            start = name;
            dot = self.significant_before(start);
        }
        Ok(start)
    }

    pub(crate) fn significant_before(&mut self, index: i32) -> i32 {
        let mut k = index - 1;
        while k >= 0 && self.tokens[k as usize].kind == Kind::Space {
            k -= 1;
        }
        k
    }

    pub(crate) fn opening_for(&mut self, close: i32, open: &str, close_text: &str) -> Res<i32> {
        let mut depth = 0;
        let mut k = close;
        while k >= 0 {
            if self.tokens[k as usize].is_punct(close_text) {
                depth += 1;
            } else if self.tokens[k as usize].is_punct(open) {
                depth -= 1;
                if depth == 0 {
                    return Ok(k);
                }
            }
            k -= 1;
        }
        Err(invalid_query(format!(
            "Syntax error: Unexpected \"{close_text}\""
        )))
    }
}

pub(crate) static COMPARISON_OPERATORS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    ["=", "!=", "<>", "<", ">", "<=", ">="]
        .into_iter()
        .collect()
});
pub(crate) static TEMPORAL_TYPES: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| ["TIMESTAMP", "DATETIME", "DATE"].into_iter().collect());
pub(crate) static TEMPORAL_FUNCTIONS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    [
        "CURRENT_TIMESTAMP",
        "CURRENT_DATETIME",
        "CURRENT_DATE",
        "TIMESTAMP",
        "DATETIME",
        "DATE",
        "TIMESTAMP_ADD",
        "TIMESTAMP_SUB",
        "TIMESTAMP_TRUNC",
        "DATETIME_ADD",
        "DATETIME_SUB",
        "DATETIME_TRUNC",
        "DATE_ADD",
        "DATE_SUB",
        "DATE_TRUNC",
        "PARSE_TIMESTAMP",
        "PARSE_DATETIME",
        "PARSE_DATE",
        "TIMESTAMP_SECONDS",
        "TIMESTAMP_MILLIS",
        "TIMESTAMP_MICROS",
    ]
    .into_iter()
    .collect()
});
pub(crate) static NUMERIC_TYPE_NAMES: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    ["NUMERIC", "BIGNUMERIC", "DECIMAL", "BIGDECIMAL"]
        .into_iter()
        .collect()
});
pub(crate) static NUMERIC_KEEPING_FUNCTIONS: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| {
        [
            "SUM",
            "AVG",
            "MIN",
            "MAX",
            "ANY_VALUE",
            "ABS",
            "ROUND",
            "TRUNC",
            "CEIL",
            "CEILING",
            "FLOOR",
        ]
        .into_iter()
        .collect()
    });
pub(crate) static COMMON_TYPE_FUNCTIONS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    ["COALESCE", "IFNULL", "IF", "GREATEST", "LEAST", "NULLIF"]
        .into_iter()
        .collect()
});
pub(crate) static MULTIPLICATIVE: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| ["*", "/"].into_iter().collect());
pub(crate) static ADDITIVE: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| ["+", "-"].into_iter().collect());

impl<'a> Translator<'a> {
    pub(crate) fn cast_numeric_averages(&mut self) -> Res<()> {
        let mut i = self.tokens.len() as i32 - 1;
        while i >= 0 {
            let open = self.next_significant(i + 1, self.tokens.len() as i32);
            if !self.tokens[i as usize].is_keyword("AVG")
                || open < 0
                || !self.tokens[open as usize].is_punct("(")
            {
                i -= 1;
                continue;
            }
            let close = self.matching_paren(open)?;
            let args = self.argument_ranges(open, close);
            if args.len() != 1 {
                i -= 1;
                continue;
            }
            let mut argument = args[0][0];
            let modifier = self.next_significant(argument, args[0][1]);
            if modifier >= 0 && self.tokens[modifier as usize].is_keyword("DISTINCT") {
                argument = modifier + 1;
            }
            if !self.value_numeric(argument, args[0][1])? {
                i -= 1;
                continue;
            }
            let mut end = close;
            let over = self.next_significant(close + 1, self.tokens.len() as i32);
            if over >= 0 && self.tokens[over as usize].is_keyword("OVER") {
                let window = self.next_significant(over + 1, self.tokens.len() as i32);
                end = if window < 0 {
                    over
                } else if self.tokens[window as usize].is_punct("(") {
                    self.matching_paren(window)?
                } else {
                    window
                };
            }
            // Ordinary tokens, so later passes (an implicit alias after the call, for one) read a plain cast.
            let cast_end = Lexer::new(" AS NUMERIC)").tokenize()?;
            self.tokens
                .splice((end + 1) as usize..(end + 1) as usize, cast_end);
            let cast_start = Lexer::new("CAST(").tokenize()?;
            self.tokens.splice(i as usize..i as usize, cast_start);
            i -= 1;
        }
        Ok(())
    }

    pub(crate) fn type_decimal_literals(&mut self) -> Res<()> {
        let mut i = 0;
        while i < self.tokens.len() as i32 {
            let token = self.tokens[i as usize].clone();
            let text = if token.kind == Kind::Number {
                jlower(&token.text)
            } else {
                String::new()
            };
            if (text.contains('.') || text.contains('e')) && !self.keeps_decimal(i)? {
                self.float_literals.insert(&token, ());
            }
            i += 1;
        }
        Ok(())
    }

    pub(crate) fn keeps_decimal(&mut self, literal: i32) -> Res<bool> {
        let next = self.next_significant(literal + 1, self.tokens.len() as i32);
        let signed = self.signed_start(literal);
        if next >= 0 && self.tokens[next as usize].is_keyword("PERCENT")
            || self.assigned_value(signed, literal)?
        {
            return Ok(true);
        }
        let group = self.literal_group(literal)?;
        if group[0] != literal && self.assigned_value(group[0], group[1])? {
            return Ok(true);
        }
        let mut operands: Vec<Vec<i32>> = Vec::new();
        let mut operators: Vec<String> = Vec::new();
        self.operand_chain(group[0], group[1], &mut operands, &mut operators)?;
        let mut decisions: IndexMap<i32, bool> = IndexMap::new();
        let sides = self.chain_sides(&operands, &operators, &mut decisions)?;
        if sides.len() > 1 {
            for (s, side) in sides.iter().enumerate() {
                if side.type_ == DecimalType::Literal {
                    let mut numeric = false;
                    for (o, other) in sides.iter().enumerate() {
                        numeric |= o != s && other.type_ == DecimalType::Numeric;
                    }
                    decisions.insert(side.literal, numeric);
                }
            }
        } else if sides[0].type_ == DecimalType::Literal {
            let numeric = self.sibling_numeric(group[0], group[1])?
                || self.compared_numeric(group[0], group[1])?
                || self.numeric_target(group[0], group[1])?;
            decisions.insert(sides[0].literal, numeric);
        }
        Ok(decisions.get(&literal).copied().unwrap_or(false))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DecimalType {
    Numeric,
    Float,
    Other,
    Literal,
}

#[derive(Debug, Clone)]
pub(crate) struct Typed {
    pub(crate) type_: DecimalType,
    pub(crate) literal: i32,
}

impl Typed {
    pub(crate) const NUMERIC: Typed = Typed {
        type_: DecimalType::Numeric,
        literal: -1,
    };
    pub(crate) const FLOAT: Typed = Typed {
        type_: DecimalType::Float,
        literal: -1,
    };
    pub(crate) const OTHER: Typed = Typed {
        type_: DecimalType::Other,
        literal: -1,
    };
}

impl<'a> Translator<'a> {
    pub(crate) fn literal_group(&mut self, literal: i32) -> Res<Vec<i32>> {
        let mut start = self.signed_start(literal);
        let mut end = literal;
        loop {
            let open = self.significant_before(start);
            let close = self.next_significant(end + 1, self.tokens.len() as i32);
            let name = if open < 0 {
                -1
            } else {
                self.significant_before(open)
            };
            if open < 0
                || close < 0
                || !self.tokens[open as usize].is_punct("(")
                || self.matching_paren(open)? != close
                || !self.grouping_parenthesis(open)
                || name >= 0
                    && (self.tokens[name as usize].is_keyword("IN")
                        || self.tokens[name as usize].is_keyword("VALUES"))
                || self.type_angle_open(name) >= 0
            {
                return Ok(vec![start, end]);
            }
            start = self.signed_start(open);
            end = close;
        }
    }

    pub(crate) fn chain_sides(
        &mut self,
        operands: &[Vec<i32>],
        operators: &[String],
        decisions: &mut IndexMap<i32, bool>,
    ) -> Res<Vec<Typed>> {
        let mut sides = Vec::new();
        let mut from = 0;
        for k in 0..=operators.len() {
            if k == operators.len() || COMPARISON_OPERATORS.contains(operators[k].as_str()) {
                let mut terms = Vec::new();
                let mut term_start = from;
                for f in from..=k {
                    if f == k || ADDITIVE.contains(operators[f].as_str()) {
                        let mut factors = Vec::new();
                        for operand in &operands[term_start..=f] {
                            factors.push(self.operand_type(operand[0], operand[1])?);
                        }
                        terms.push(sequence_type(&factors, decisions)?);
                        term_start = f + 1;
                    }
                }
                sides.push(sequence_type(&terms, decisions)?);
                from = k + 1;
            }
        }
        Ok(sides)
    }
}

pub(crate) fn sequence_type(items: &[Typed], decisions: &mut IndexMap<i32, bool>) -> Res<Typed> {
    let mut result = items[0].clone();
    for next in &items[1..] {
        let next_literal = next.type_ == DecimalType::Literal;
        result = match result.type_ {
            DecimalType::Literal => {
                let numeric = next.type_ == DecimalType::Numeric;
                decisions.insert(result.literal, numeric);
                if next_literal {
                    decisions.insert(next.literal, false);
                }
                if numeric {
                    Typed::NUMERIC
                } else {
                    Typed::FLOAT
                }
            }
            DecimalType::Numeric => {
                if next_literal {
                    decisions.insert(next.literal, true);
                }
                if next.type_ == DecimalType::Float {
                    Typed::FLOAT
                } else {
                    Typed::NUMERIC
                }
            }
            DecimalType::Float => {
                if next_literal {
                    decisions.insert(next.literal, false);
                }
                Typed::FLOAT
            }
            DecimalType::Other => {
                if next_literal {
                    decisions.insert(next.literal, false);
                }
                if next_literal {
                    Typed::FLOAT
                } else if next.type_ == DecimalType::Other {
                    Typed::OTHER
                } else if next.type_ == DecimalType::Numeric {
                    Typed::NUMERIC
                } else {
                    Typed::FLOAT
                }
            }
        };
    }
    Ok(result)
}

impl<'a> Translator<'a> {
    pub(crate) fn operand_type(&mut self, start: i32, end: i32) -> Res<Typed> {
        let mut first = start;
        if self.tokens[first as usize].is_punct("-") || self.tokens[first as usize].is_punct("+") {
            first = self.next_significant(first + 1, end + 1);
            if first < 0 {
                return Ok(Typed::OTHER);
            }
        }
        let token = self.tokens[first as usize].clone();
        if first == end && token.kind == Kind::Number {
            let text = jlower(&token.text);
            return Ok(if text.contains('.') || text.contains('e') {
                Typed {
                    type_: DecimalType::Literal,
                    literal: first,
                }
            } else {
                Typed::OTHER
            });
        }
        if token.is_punct("(")
            && self.matching_paren(first)? == end
            && self.grouping_parenthesis(first)
        {
            return self.value_type(first + 1, end);
        }
        Ok(if self.visibly_numeric(start, end)? {
            Typed::NUMERIC
        } else {
            Typed::OTHER
        })
    }

    pub(crate) fn operand_chain(
        &mut self,
        start: i32,
        end: i32,
        operands: &mut Vec<Vec<i32>>,
        operators: &mut Vec<String>,
    ) -> Res<()> {
        operands.push(vec![start, end]);
        loop {
            let op = self.significant_before(operands[0][0]);
            if op < 0 || !self.chain_operator(op) {
                break;
            }
            let last = self.significant_before(op);
            if last < 0 || !self.ends_operand_1(last) {
                break;
            }
            let begin = self.operand_start(last)?;
            if begin < 0 {
                break;
            }
            operands.insert(0, vec![self.signed_start(begin), last]);
            operators.insert(0, self.tokens[op as usize].text.clone());
        }
        loop {
            let op = self.next_significant(
                operands[operands.len() - 1][1] + 1,
                self.tokens.len() as i32,
            );
            if op < 0 || !self.chain_operator(op) {
                break;
            }
            let mut begin = self.next_significant(op + 1, self.tokens.len() as i32);
            let sign = begin;
            if begin >= 0
                && (self.tokens[begin as usize].is_punct("-")
                    || self.tokens[begin as usize].is_punct("+"))
            {
                begin = self.next_significant(begin + 1, self.tokens.len() as i32);
            }
            if begin < 0 {
                break;
            }
            let last = if self.tokens[begin as usize].is_punct("(") {
                self.matching_paren(begin)?
            } else {
                self.operand_end(begin)?
            };
            if last < begin {
                break;
            }
            operands.push(vec![sign, last]);
            operators.push(self.tokens[op as usize].text.clone());
        }
        Ok(())
    }

    pub(crate) fn compared_numeric(&mut self, start: i32, end: i32) -> Res<bool> {
        let size = self.tokens.len() as i32;
        let left = self.significant_before(start);
        let mut right = self.next_significant(end + 1, size);
        if left >= 0
            && (self.tokens[left as usize].is_punct("(")
                || self.tokens[left as usize].is_punct(","))
        {
            let open = if self.tokens[left as usize].is_punct("(") {
                left
            } else {
                self.opener_before(left)
            };
            let in_ = if open < 0 {
                -1
            } else {
                self.significant_before(open)
            };
            if in_ >= 0 && self.tokens[in_ as usize].is_keyword("IN") {
                return self.compared_value_numeric(in_);
            }
        }
        if left >= 0 && self.tokens[left as usize].is_keyword("BETWEEN") {
            let and = self.between_and(left)?;
            return Ok(self.compared_value_numeric(left)? || and >= 0 && self.bound_numeric(and)?);
        }
        if left >= 0 && self.tokens[left as usize].is_keyword("AND") {
            let between = self.and_between(left)?;
            if between >= 0 {
                return Ok(self.compared_value_numeric(between)?
                    || self.value_numeric(between + 1, left)?);
            }
        }
        if right >= 0 && self.tokens[right as usize].is_keyword("NOT") {
            right = self.next_significant(right + 1, size);
        }
        if right >= 0 && self.tokens[right as usize].is_keyword("IN") {
            let open = self.next_significant(right + 1, size);
            if open < 0 || !self.tokens[open as usize].is_punct("(") {
                return Ok(false);
            }
            let close = self.matching_paren(open)?;
            if self.is_query(open + 1, close)? {
                return Ok(false);
            }
            for value in self.argument_ranges(open, close) {
                if self.value_numeric(value[0], value[1])? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        if right >= 0 && self.tokens[right as usize].is_keyword("BETWEEN") {
            let and = self.between_and(right)?;
            return Ok(
                and >= 0 && (self.value_numeric(right + 1, and)? || self.bound_numeric(and)?)
            );
        }
        Ok(false)
    }

    pub(crate) fn type_angle_open(&mut self, close: i32) -> i32 {
        if close < 0 || !self.tokens[close as usize].is_punct(">") {
            return -1;
        }
        let mut nesting = 0;
        let mut i = close - 1;
        while i >= 0 {
            if self.tokens[i as usize].is_punct(">") {
                nesting += 1;
            } else if self.tokens[i as usize].is_punct("<") {
                if nesting == 0 {
                    let keyword = self.significant_before(i);
                    return if keyword >= 0
                        && (self.tokens[keyword as usize].is_keyword("STRUCT")
                            || self.tokens[keyword as usize].is_keyword("ARRAY"))
                    {
                        i
                    } else {
                        -1
                    };
                }
                nesting -= 1;
            }
            i -= 1;
        }
        -1
    }

    pub(crate) fn numeric_target(&mut self, start: i32, end: i32) -> Res<bool> {
        let left = self.significant_before(start);
        let right = self.next_significant(end + 1, self.tokens.len() as i32);
        if left < 0 || right < 0 {
            return Ok(false);
        }
        if self.tokens[left as usize].is_punct("(") && self.tokens[right as usize].is_keyword("AS")
        {
            let name = self.significant_before(left);
            let type_ = self.next_significant(right + 1, self.tokens.len() as i32);
            return Ok(name >= 0
                && (self.tokens[name as usize].is_keyword("CAST")
                    || self.tokens[name as usize].is_keyword("SAFE_CAST"))
                && type_ >= 0
                && NUMERIC_TYPE_NAMES.contains(self.tokens[type_ as usize].upper().as_str()));
        }
        let l = self.tokens[left as usize].clone();
        let r = self.tokens[right as usize].clone();
        let element = (l.is_punct("(") || l.is_punct(",") || l.is_punct("["))
            && (r.is_punct(")") || r.is_punct(",") || r.is_punct("]"));
        if !element {
            return Ok(false);
        }
        let open = if l.is_punct(",") {
            self.opener_before(left)
        } else {
            left
        };
        let function = if open < 0 || !self.tokens[open as usize].is_punct("(") {
            -1
        } else {
            self.significant_before(open)
        };
        let numeric_arguments =
            if function < 0 || self.tokens[function as usize].kind != Kind::Ident {
                None
            } else {
                self.numeric_function_parameters
                    .get(&jlower(self.tokens[function as usize].identifier_text()))
                    .cloned()
            };
        if let Some(numeric_arguments) = numeric_arguments {
            let close = self.matching_paren(open)?;
            let args = self.argument_ranges(open, close);
            for (arg, numeric) in args.iter().zip(numeric_arguments.iter()) {
                if arg[0] <= start && start < arg[1] {
                    return Ok(*numeric);
                }
            }
            return Ok(false);
        }
        let type_close = if open < 0 {
            -1
        } else {
            self.significant_before(open)
        };
        let type_open = self.type_angle_open(type_close);
        if type_open < 0 {
            return Ok(false);
        }
        let keyword = self.significant_before(type_open);
        let mut fields: Vec<Vec<i32>> = vec![Vec::new()];
        let mut nesting = 0;
        for i in type_open + 1..type_close {
            let token = &self.tokens[i as usize];
            if token.is_punct("<") || token.is_punct("(") {
                nesting += 1;
            } else if token.is_punct(">") || token.is_punct(")") {
                nesting -= 1;
            } else if nesting == 0 && token.is_punct(",") {
                fields.push(Vec::new());
            } else if nesting == 0 && token.kind == Kind::Ident
                && let Some(last) = fields.last_mut() {
                    last.push(i);
                }
        }
        
        let field: i32 = if self.tokens[keyword as usize].is_keyword("ARRAY")
            && self.tokens[open as usize].is_punct("[")
        {
            0
        } else if self.tokens[keyword as usize].is_keyword("STRUCT")
            && self.tokens[open as usize].is_punct("(")
        {
            let close = self.matching_paren(open)?;
            let args = self.argument_ranges(open, close);
            let mut found = -1;
            for (k, arg) in args.iter().enumerate() {
                if arg[0] <= start && start < arg[1] {
                    found = k as i32;
                }
            }
            found
        } else {
            return Ok(false);
        };
        let last = if field >= 0 && (field as usize) < fields.len() {
            fields[field as usize].last().copied()
        } else {
            None
        };
        Ok(last.is_some_and(|last| {
            NUMERIC_TYPE_NAMES.contains(self.tokens[last as usize].upper().as_str())
        }))
    }

    pub(crate) fn compared_value_numeric(&mut self, keyword: i32) -> Res<bool> {
        let mut last = self.significant_before(keyword);
        if last >= 0 && self.tokens[last as usize].is_keyword("NOT") {
            last = self.significant_before(last);
        }
        let first = if last < 0 {
            -1
        } else {
            self.operand_start(last)?
        };
        if first < 0 {
            return Ok(false);
        }
        let signed = self.signed_start(first);
        self.visibly_numeric(signed, last)
    }

    pub(crate) fn bound_numeric(&mut self, and: i32) -> Res<bool> {
        let size = self.tokens.len() as i32;
        let first = self.next_significant(and + 1, size);
        let value = if first >= 0
            && (self.tokens[first as usize].is_punct("-")
                || self.tokens[first as usize].is_punct("+"))
        {
            self.next_significant(first + 1, size)
        } else {
            first
        };
        let last = if value < 0 {
            -1
        } else if self.tokens[value as usize].is_punct("(") {
            self.matching_paren(value)?
        } else {
            self.operand_end(value)?
        };
        Ok(last >= 0 && self.value_numeric(first, last + 1)?)
    }

    pub(crate) fn between_and(&mut self, between: i32) -> Res<i32> {
        let depth = self.parenthesis_depth(between)?;
        for i in between + 1..self.tokens.len() as i32 {
            if self.parenthesis_depth(i)? < depth {
                return Ok(-1);
            }
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_keyword("AND") {
                return Ok(i);
            }
        }
        Ok(-1)
    }

    pub(crate) fn and_between(&mut self, and: i32) -> Res<i32> {
        let depth = self.parenthesis_depth(and)?;
        let mut i = and - 1;
        while i >= 0 {
            if self.parenthesis_depth(i)? != depth {
                if self.parenthesis_depth(i)? < depth {
                    return Ok(-1);
                }
                i -= 1;
                continue;
            }
            let token = &self.tokens[i as usize];
            if token.is_keyword("BETWEEN") {
                return Ok(i);
            }
            if token.is_punct(",")
                || token.is_keyword("AND")
                || token.is_keyword("OR")
                || token.is_keyword("WHERE")
                || token.is_keyword("ON")
                || token.is_keyword("WHEN")
                || token.is_keyword("THEN")
                || token.is_keyword("SELECT")
                || token.is_keyword("HAVING")
            {
                return Ok(-1);
            }
            i -= 1;
        }
        Ok(-1)
    }

    pub(crate) fn chain_operator(&mut self, index: i32) -> bool {
        let token = &self.tokens[index as usize];
        token.kind == Kind::Punct
            && (MULTIPLICATIVE.contains(token.text.as_str())
                || ADDITIVE.contains(token.text.as_str())
                || COMPARISON_OPERATORS.contains(token.text.as_str()))
    }

    pub(crate) fn ends_operand_1(&mut self, end: i32) -> bool {
        let token = &self.tokens[end as usize];
        token.kind == Kind::Number
            || token.kind == Kind::String
            || token.kind == Kind::NamedParam
            || token.kind == Kind::PositionalParam
            || token.kind == Kind::Qident
            || token.is_punct(")")
            || token.is_punct("]")
            || token.kind == Kind::Ident && !NON_ALIAS_KEYWORDS.contains(token.upper().as_str())
    }

    pub(crate) fn signed_start(&mut self, start: i32) -> i32 {
        let sign = self.significant_before(start);
        if sign >= 0
            && (self.tokens[sign as usize].is_punct("-")
                || self.tokens[sign as usize].is_punct("+"))
        {
            let before = self.significant_before(sign);
            if before < 0 || !self.ends_operand_1(before) {
                return sign;
            }
        }
        start
    }
}
