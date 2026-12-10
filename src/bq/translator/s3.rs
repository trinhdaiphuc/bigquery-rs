use super::*;
use crate::bq::meta::quote_ident;

#[derive(Debug, Clone)]
pub(crate) struct OutermostOrderBy {
    pub(crate) depth: i32,
    pub(crate) first: i32,
    pub(crate) closing: i32,
    pub(crate) order: i32,
    pub(crate) by: i32,
}

pub(crate) const SCALAR_OPERATORS: &[&str] = &[
    "+", "-", "*", "/", "%", "||", "=", "!=", "<>", "<", ">", "<=", ">=",
];

pub(crate) const SCALAR_OPERATOR_KEYWORDS: &[&str] =
    &["AND", "OR", "NOT", "IS", "LIKE", "BETWEEN", "IN"];

static ORDER_POSITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[0-9]{1,9})$").expect("valid regex"));

#[derive(Debug, Clone)]
pub(crate) struct SelectStructStar {
    pub(crate) item_index: i32,
    pub(crate) operand_start: i32,
    pub(crate) dot: i32,
    pub(crate) except_open: i32,
    pub(crate) except_close: i32,
    pub(crate) except_names: Vec<String>,
    pub(crate) excluded_fields: IndexSet<String>,
    pub(crate) replace_open: i32,
    pub(crate) replace_close: i32,
    pub(crate) replaced_fields: IndexSet<String>,
    pub(crate) fields: Option<IndexSet<String>>,
}

impl SelectStructStar {
    pub(crate) fn has_clause(&self) -> bool {
        self.except_open >= 0 || self.replace_open >= 0
    }
}

#[derive(Debug, Clone)]
pub(crate) struct GroupedTail {
    pub(crate) tokens: Vec<Tok>,
    pub(crate) helpers: Vec<ExtraHelper>,
}

#[derive(Debug, Clone)]
pub(crate) struct ExtraHelper {
    pub(crate) alias: String,
    pub(crate) expression: Vec<Tok>,
}

fn lex(sql: &str) -> Res<Vec<Tok>> {
    Lexer::new(sql).tokenize()
}

fn slice(tokens: &[Tok], from: i32, to: i32) -> Vec<Tok> {
    tokens[from as usize..to as usize].to_vec()
}

fn is_ident_like(token: &Tok) -> bool {
    token.kind == Kind::Ident || token.kind == Kind::Qident
}

fn quoted_list<'a>(names: impl Iterator<Item = &'a String>) -> String {
    names.map(|n| quote_ident(n)).collect::<Vec<_>>().join(", ")
}

fn legacy_type(type_: &str) -> String {
    match type_.to_uppercase().as_str() {
        "INT64" => "INTEGER".to_string(),
        "FLOAT64" => "FLOAT".to_string(),
        "BOOL" => "BOOLEAN".to_string(),
        "STRUCT" => "RECORD".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn column_type(item: &[Tok], pos: &mut i32) -> Res<TableFieldSchema> {
    let mut field = TableFieldSchema {
        mode: Some("NULLABLE".to_string()),
        ..Default::default()
    };
    if *pos as usize >= item.len() {
        return Err(invalid_query(format!(
            "Column {} has no type",
            item[0].text
        )));
    }
    let type_ = item[*pos as usize].upper();
    *pos += 1;
    if type_ == "ARRAY" {
        expect_punct(item, pos, "<")?;
        let mut element = column_type(item, pos)?;
        expect_punct(item, pos, ">")?;
        element.mode = Some("REPEATED".to_string());
        return Ok(element);
    }
    if type_ == "STRUCT" {
        expect_punct(item, pos, "<")?;
        let mut children = Vec::new();
        while (*pos as usize) < item.len() && !item[*pos as usize].is_punct(">") {
            if !children.is_empty() {
                expect_punct(item, pos, ",")?;
            }
            let name = item[*pos as usize].identifier_text().to_string();
            *pos += 1;
            let mut child = column_type(item, pos)?;
            child.name = Some(name);
            if (*pos as usize + 1) < item.len()
                && item[*pos as usize].is_keyword("NOT")
                && item[*pos as usize + 1].is_keyword("NULL")
            {
                child.mode = Some("REQUIRED".to_string());
                *pos += 2;
            }
            children.push(child);
        }
        expect_punct(item, pos, ">")?;
        field.type_ = Some("RECORD".to_string());
        field.fields = Some(children);
        return Ok(field);
    }
    field.type_ = Some(legacy_type(match type_.as_str() {
        "INT" | "SMALLINT" | "INTEGER" | "BIGINT" | "TINYINT" | "BYTEINT" => "INT64",
        "DECIMAL" => "NUMERIC",
        "BIGDECIMAL" => "BIGNUMERIC",
        _ => &type_,
    }));
    if (*pos as usize) < item.len() && item[*pos as usize].is_punct("(") {
        let mut depth = 0;
        while (*pos as usize) < item.len() {
            let t = item[*pos as usize].clone();
            *pos += 1;
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
        }
    }
    Ok(field)
}

pub(crate) fn expect_punct(item: &[Tok], pos: &mut i32, punct: &str) -> Res<()> {
    if (*pos as usize) < item.len() && item[*pos as usize].is_punct(punct) {
        *pos += 1;
        return Ok(());
    }
    Err(invalid_query(format!(
        "Syntax error in column definition: expected \"{punct}\""
    )))
}

pub(crate) fn option_value(item: &[Tok], pos: &mut i32, key: &str) -> Option<String> {
    if *pos as usize >= item.len() || !item[*pos as usize].is_punct("(") {
        return None;
    }
    let mut value = None;
    let mut depth = 0;
    while (*pos as usize) < item.len() {
        let p = *pos as usize;
        let t = &item[p];
        if t.is_punct("(") {
            depth += 1;
        } else if t.is_punct(")") {
            depth -= 1;
            if depth == 0 {
                *pos += 1;
                break;
            }
        } else if depth == 1
            && t.is_keyword(key)
            && p + 2 < item.len()
            && item[p + 1].is_punct("=")
            && item[p + 2].kind == Kind::String
        {
            value = item[p + 2].value.clone();
        }
        *pos += 1;
    }
    value
}

pub(crate) fn statement_type(sql: &str) -> Res<String> {
    for t in Lexer::new(sql).tokenize()? {
        if t.kind == Kind::Space || t.is_punct("(") {
            continue;
        }
        if t.kind == Kind::Ident {
            let upper = t.upper();
            return Ok(if upper == "WITH" {
                "SELECT".to_string()
            } else {
                upper
            });
        }
        return Ok("UNKNOWN".to_string());
    }
    Ok("UNKNOWN".to_string())
}

pub(crate) fn identifier_path(item: &[Tok]) -> Option<Vec<String>> {
    if item.len().is_multiple_of(2) {
        return None;
    }
    let mut path = Vec::new();
    for (i, token) in item.iter().enumerate() {
        if i % 2 == 1 {
            if !token.is_punct(".") {
                return None;
            }
        } else if is_ident_like(token) {
            path.push(token.identifier_text().to_string());
        } else {
            return None;
        }
    }
    Some(path)
}

impl<'a> Translator<'a> {
    pub(crate) fn significant_indexes(&mut self) -> Vec<i32> {
        (0..self.tokens.len())
            .filter(|&i| self.tokens[i].kind != Kind::Space)
            .map(|i| i as i32)
            .collect()
    }

    pub(crate) fn keyword_at(&mut self, sig: &[i32], at: i32, keyword: &str) -> bool {
        (at as usize) < sig.len() && self.tokens[sig[at as usize] as usize].is_keyword(keyword)
    }

    pub(crate) fn expect_keyword(&mut self, sig: &[i32], at: i32, keyword: &str) -> Res<()> {
        if !self.keyword_at(sig, at, keyword) {
            return Err(invalid_query(format!(
                "Syntax error: Expected keyword {keyword}"
            )));
        }
        Ok(())
    }

    pub(crate) fn path_at(&mut self, sig: &[i32], at: i32) -> Res<Path> {
        if at as usize >= sig.len() {
            return Err(invalid_query("Syntax error: Unexpected end of statement"));
        }
        let mut segments = Vec::new();
        let mut k = sig[at as usize];
        loop {
            let t = self.tokens[k as usize].clone();
            if t.kind == Kind::Qident {
                segments.extend(t.val().split('.').map(str::to_string));
            } else if t.kind == Kind::Ident {
                segments.push(t.text.clone());
            } else {
                return Err(invalid_query(format!(
                    "Syntax error: Expected a name but got \"{}\"",
                    t.text
                )));
            }
            let len = self.tokens.len() as i32;
            let dot = self.next_significant(k + 1, len);
            if dot >= 0 && self.tokens[dot as usize].is_punct(".") {
                let name = self.next_significant(dot + 1, len);
                if name >= 0 && is_ident_like(&self.tokens[name as usize]) {
                    k = name;
                    continue;
                }
            }
            return Ok(Path {
                segments,
                end: k + 1,
            });
        }
    }

    pub(crate) fn has_top_level_keyword(&mut self, keyword: &str) -> bool {
        let mut depth = 0;
        for t in &self.tokens {
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if depth == 0 && t.is_keyword(keyword) {
                return true;
            }
        }
        false
    }

    pub(crate) fn top_level_as_select(&mut self, from: i32) -> i32 {
        let mut depth = 0;
        let len = self.tokens.len() as i32;
        for k in from..len {
            let t = self.tokens[k as usize].clone();
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if depth == 0 && t.is_keyword("AS") {
                let next = self.next_significant(k + 1, len);
                if next >= 0 {
                    let n = &self.tokens[next as usize];
                    if n.is_keyword("SELECT") || n.is_keyword("WITH") || n.is_punct("(") {
                        return k;
                    }
                }
            }
        }
        -1
    }

    pub(crate) fn text_2(&mut self, from: i32, to: i32) -> String {
        let mut sb = String::new();
        for k in from..to {
            sb.push_str(&self.tokens[k as usize].text);
        }
        sb
    }

    pub(crate) fn column_definitions(
        &mut self,
        open: i32,
        close: i32,
    ) -> Res<Vec<TableFieldSchema>> {
        let mut fields = Vec::new();
        for item in self.column_items(open, close) {
            if item.is_empty() {
                continue;
            }
            if item[0].is_keyword("PRIMARY")
                || item[0].is_keyword("FOREIGN")
                || item[0].is_keyword("CONSTRAINT")
            {
                continue;
            }
            let mut pos = 1;
            let mut field = column_type(&item, &mut pos)?;
            field.name = Some(item[0].identifier_text().to_string());
            while (pos as usize) < item.len() {
                let t = item[pos as usize].clone();
                if t.is_keyword("NOT")
                    && (pos as usize + 1) < item.len()
                    && item[pos as usize + 1].is_keyword("NULL")
                {
                    field.mode = Some("REQUIRED".to_string());
                    pos += 2;
                } else if t.is_keyword("OPTIONS") {
                    pos += 1;
                    if let Some(description) = option_value(&item, &mut pos, "description") {
                        field.description = Some(description);
                    }
                } else {
                    pos += 1;
                }
            }
            fields.push(field);
        }
        Ok(fields)
    }

    pub(crate) fn column_items(&mut self, open: i32, close: i32) -> Vec<Vec<Tok>> {
        let mut items = Vec::new();
        let mut current: Vec<Tok> = Vec::new();
        let mut parens = 0;
        let mut angles = 0;
        let mut previous: Option<Tok> = None;
        for t in self.significant_2(open + 1, close) {
            if t.is_punct("(") {
                parens += 1;
            } else if t.is_punct(")") {
                parens -= 1;
            } else if t.is_punct("<")
                && previous
                    .as_ref()
                    .is_some_and(|p| p.is_keyword("ARRAY") || p.is_keyword("STRUCT"))
            {
                angles += 1;
            } else if t.is_punct(">>") && angles > 0 {
                angles -= 2;
                current.push(Token::new(Kind::Punct, ">", None));
                current.push(Token::new(Kind::Punct, ">", None));
                previous = Some(t);
                continue;
            } else if t.is_punct(">") && angles > 0 {
                angles -= 1;
            } else if t.is_punct(",") && parens == 0 && angles == 0 {
                items.push(std::mem::take(&mut current));
                previous = Some(t);
                continue;
            }
            current.push(t.clone());
            previous = Some(t);
        }
        if !current.is_empty() {
            items.push(current);
        }
        items
    }

    pub(crate) fn run(&mut self, sql: &str) -> Res<Translation> {
        self.prepare(Some(sql))?;
        self.bind_positional_parameters()?;
        let statement = statement_type(sql)?;
        if statement != "SELECT" {
            return Err(invalid_query(format!(
                "Statement type {statement} is not supported by the floci BigQuery emulator yet; only SELECT queries run on the SQL engine."
            )));
        }
        self.query_result = true;
        self.collect_cte_names()?;
        self.coerce_lowercase_temporal_parameters()?;
        self.type_decimal_literals()?;
        self.cast_numeric_averages()?;
        self.top_level_output_names = self.top_level_output_names()?;
        self.duplicate_output_names = duplicate_names(self.top_level_output_names.as_deref());
        self.validate_select_name_ambiguity()?;
        self.validate_source_references_0()?;
        self.validate_window_references()?;
        self.validate_source_star_lists()?;
        self.validate_pivot_references_0()?;
        self.rewrite_source_star_exclusions()?;
        self.rewrite_unpivot_stars()?;
        self.augment_pivot_star_exclusions()?;
        self.name_nested_duplicate_outputs()?;
        self.rewrite_typed_array_literals()?;
        self.rewrite_typed_struct_constructors()?;
        self.group_by_select_alias_positions_0()?;
        self.order_by_expression_select_aliases_0()?;
        self.rewrite_array_subscripts()?;
        self.quote_implicit_select_aliases();
        self.expand_having_struct_alias_fields()?;
        self.expand_qualify_struct_alias_fields()?;
        self.expand_order_by_struct_alias_fields()?;
        self.rewrite_pivot_syntax()?;
        self.rewrite_select_as_struct()?;
        self.rewrite_indexed_struct_wildcards()?;
        self.quote_implicit_select_aliases();
        self.expand_having_struct_alias_fields()?;
        self.expand_qualify_struct_alias_fields()?;
        self.expand_order_by_struct_alias_fields()?;
        self.rewrite_pivot_syntax()?;
        self.name_anonymous_columns();
        self.rewrite_struct_star_exclusions()?;
        self.expand_struct_stars()?;
        self.order_nan_like_big_query()?;
        self.wrap_duplicate_output_names()?;
        let replacement_star_exclusion = self.replacement_star_exclusion()?;
        self.wrap_set_operations_ordered_by_field()?;
        let len = self.tokens.len() as i32;
        let mut rendered = jtrim(&self.render(0, len)?).to_string();
        if let Some(exclusion) = &replacement_star_exclusion {
            rendered = format!("SELECT *{exclusion} FROM ({rendered}) AS \"_floci_star_replace\"");
        }
        let missing_struct_fields = self.missing_struct_fields.clone();
        let order_by_field_paths =
            self.order_by_field_paths(replacement_star_exclusion.as_deref())?;
        let order_by_types = self.order_by_types(replacement_star_exclusion.as_deref())?;
        Ok(Translation {
            sql: rendered,
            tables: self.tables.clone(),
            information_schema: self.information_schema.clone(),
            needs_unicode_case_fold: self.needs_unicode_case_fold,
            duplicate_output_names: self.duplicate_output_names.clone(),
            missing_struct_fields,
            order_by_field_paths,
            order_by_types,
        })
    }

    pub(crate) fn order_by_field_paths(
        &mut self,
        replacement_star_exclusion: Option<&str>,
    ) -> Res<Option<OrderByFieldPaths>> {
        let Some(outermost) = self.outermost_order_by()? else {
            return Ok(None);
        };
        let OutermostOrderBy {
            depth,
            first,
            closing,
            order,
            by,
        } = outermost;
        let end = self.clause_end(by + 1, depth)?;
        let mut paths: Vec<Vec<String>> = Vec::new();
        let mut i = by + 1;
        while i < end {
            if self.tokens[i as usize].is_punct("(") {
                let close = self.matching_paren(i)?;
                if self.is_query(i + 1, close)? {
                    i = close + 1;
                    continue;
                }
            }
            let before = self.previous_significant_before(i);
            if !self.is_identifier_token(i)
                || before > by && self.tokens[before as usize].is_punct(".")
            {
                i += 1;
                continue;
            }
            let mut path = vec![self.tokens[i as usize].identifier_text().to_string()];
            let mut last = i;
            let mut dot = self.next_significant(last + 1, end);
            let mut next = if dot < 0 {
                -1
            } else {
                self.next_significant(dot + 1, end)
            };
            while next >= 0
                && self.tokens[dot as usize].is_punct(".")
                && self.is_identifier_token(next)
            {
                path.push(self.tokens[next as usize].identifier_text().to_string());
                last = next;
                dot = self.next_significant(last + 1, end);
                next = if dot < 0 {
                    -1
                } else {
                    self.next_significant(dot + 1, end)
                };
            }
            let token = self.tokens[i as usize].clone();
            if let Some(renamed) = self.renamed_paths.get(&token).cloned()
                && path.len() as i32 > renamed.names
            {
                let mut from_alias = vec![renamed.alias.clone()];
                from_alias.extend_from_slice(&path[renamed.names as usize..]);
                path = from_alias;
            }
            if path.len() > 1 {
                paths.push(path);
            }
            i = last + 1;
        }
        if paths.is_empty() {
            return Ok(None);
        }
        let stop = if depth > 0 {
            closing + 1
        } else {
            self.tokens.len() as i32
        };
        let head = self.render(if depth > 0 { first } else { 0 }, order)?;
        let rest = self.render(end, end.max(stop))?;
        let mut without_order_by = jtrim(&(head + &rest)).to_string();
        if let Some(exclusion) = replacement_star_exclusion {
            without_order_by =
                format!("SELECT *{exclusion} FROM ({without_order_by}) AS \"_floci_star_replace\"");
        }
        Ok(Some(OrderByFieldPaths {
            sql_without_order_by: without_order_by,
            paths,
        }))
    }

    pub(crate) fn outermost_order_by(&mut self) -> Res<Option<OutermostOrderBy>> {
        let len = self.tokens.len() as i32;
        let mut depth = 0;
        let mut first = self.next_significant(0, len);
        let mut closing = self.previous_significant_before(len);
        while first >= 0
            && closing > first
            && self.tokens[first as usize].is_punct("(")
            && self.matching_paren(first)? == closing
        {
            depth += 1;
            first = self.next_significant(first + 1, closing);
            closing = self.previous_significant_before(closing);
        }
        for i in (0..len).rev() {
            let by = self.next_significant(i + 1, len);
            if self.tokens[i as usize].is_keyword("ORDER")
                && self.parenthesis_depth(i)? == depth
                && by >= 0
                && self.tokens[by as usize].is_keyword("BY")
            {
                return Ok(Some(OutermostOrderBy {
                    depth,
                    first,
                    closing,
                    order: i,
                    by,
                }));
            }
        }
        Ok(None)
    }

    pub(crate) fn order_by_types(
        &mut self,
        replacement_star_exclusion: Option<&str>,
    ) -> Res<Option<OrderByTypes>> {
        let Some(outermost) = self.outermost_order_by()? else {
            return Ok(None);
        };
        let depth = outermost.depth;
        let start = if depth > 0 { outermost.first } else { 0 };
        let mut select = -1;
        for i in start..outermost.order {
            if self.tokens[i as usize].is_keyword("SELECT") && self.parenthesis_depth(i)? == depth {
                if select >= 0 {
                    return Ok(None);
                }
                select = i;
            }
        }
        let select_list = if select < 0 {
            None
        } else {
            self.select_items(select)
        };
        let Some(select_list) = select_list else {
            return Ok(None);
        };
        let end = self.clause_end(outermost.by + 1, depth)?;
        let mut items: Vec<OrderByItem> = Vec::new();
        let mut appended = String::new();
        for range in self.order_item_ranges(outermost.by + 1, end) {
            let expression_end = self.without_sort_modifiers(range[0], range[1]);
            let item = self.significant_2(range[0], expression_end);
            if item.is_empty() || self.applies_scalar_operator(range[0], expression_end) {
                continue;
            }
            let only = item[0].clone();
            if item.len() == 1 && only.kind == Kind::Number && ORDER_POSITION.is_match(&only.text) {
                items.push(OrderByItem {
                    position: only.text.parse::<i32>().expect("NumberFormatException"),
                    path: None,
                    column: None,
                });
                continue;
            }
            let column = format!("_floci_order_{}", items.len() + 1);
            let rendered = self.render(range[0], expression_end)?;
            appended.push_str(&format!(", {} AS \"{column}\"", jtrim(&rendered)));
            let mut path = identifier_path(&item);
            let renamed = self.renamed_paths.get(&only).cloned();
            if let (Some(p), Some(renamed)) = (&path, &renamed)
                && p.len() as i32 >= renamed.names
            {
                let mut from_alias = vec![renamed.alias.clone()];
                from_alias.extend_from_slice(&p[renamed.names as usize..]);
                path = Some(from_alias);
            }
            items.push(OrderByItem {
                position: 0,
                path,
                column: Some(column),
            });
        }
        if items.is_empty() {
            return Ok(None);
        }
        let insert_at = select_list.last().expect("NoSuchElementException")[1];
        let stop = if depth > 0 {
            outermost.closing + 1
        } else {
            self.tokens.len() as i32
        };
        let head = self.render(start, insert_at)?;
        let middle = self.render(insert_at, outermost.order)?;
        let rest = self.render(end, end.max(stop))?;
        let mut typing_sql = jtrim(&format!(
            "{}{appended} {} {rest}",
            head.trim_end_matches(is_whitespace),
            jstrip(&middle)
        ))
        .to_string();
        if let Some(exclusion) = replacement_star_exclusion {
            typing_sql =
                format!("SELECT *{exclusion} FROM ({typing_sql}) AS \"_floci_star_replace\"");
        }
        Ok(Some(OrderByTypes { items, typing_sql }))
    }

    pub(crate) fn order_item_ranges(&mut self, start: i32, end: i32) -> Vec<Vec<i32>> {
        let mut ranges = Vec::new();
        let mut nesting = 0;
        let mut item_start = start;
        for i in start..end {
            let token = &self.tokens[i as usize];
            if token.is_punct("(") || token.is_punct("[") || token.is_punct("{") {
                nesting += 1;
            } else if token.is_punct(")") || token.is_punct("]") || token.is_punct("}") {
                nesting -= 1;
            } else if nesting == 0 && token.is_punct(",") {
                ranges.push(vec![item_start, i]);
                item_start = i + 1;
            }
        }
        ranges.push(vec![item_start, end]);
        ranges
    }

    pub(crate) fn without_sort_modifiers(&mut self, start: i32, end: i32) -> i32 {
        let mut last = self.previous_significant_before(end);
        if last > start
            && (self.tokens[last as usize].is_keyword("FIRST")
                || self.tokens[last as usize].is_keyword("LAST"))
        {
            let nulls = self.previous_significant_before(last);
            if nulls > start && self.tokens[nulls as usize].is_keyword("NULLS") {
                last = self.previous_significant_before(nulls);
            }
        }
        if last > start
            && (self.tokens[last as usize].is_keyword("ASC")
                || self.tokens[last as usize].is_keyword("DESC"))
        {
            last = self.previous_significant_before(last);
        }
        last + 1
    }

    pub(crate) fn applies_scalar_operator(&mut self, start: i32, end: i32) -> bool {
        let mut nesting = 0;
        let mut operator = false;
        for i in start..end {
            let token = &self.tokens[i as usize];
            if token.is_punct("(") || token.is_punct("[") || token.is_punct("{") {
                nesting += 1;
            } else if token.is_punct(")") || token.is_punct("]") || token.is_punct("}") {
                nesting -= 1;
            } else if nesting == 0 {
                if token.is_keyword("CASE") {
                    return false;
                }
                operator |= token.kind == Kind::Punct
                    && SCALAR_OPERATORS.contains(&token.text.as_str())
                    || token.kind == Kind::Ident
                        && SCALAR_OPERATOR_KEYWORDS.contains(&token.upper().as_str());
            }
        }
        operator
    }

    pub(crate) fn is_identifier_token(&mut self, i: i32) -> bool {
        is_ident_like(&self.tokens[i as usize])
    }

    pub(crate) fn rewrite_struct_star_exclusions(&mut self) -> Res<()> {
        while self.rewrite_one_struct_star_exclusion()? {}
        Ok(())
    }

    pub(crate) fn rewrite_one_struct_star_exclusion(&mut self) -> Res<bool> {
        let mut select = 0;
        while (select as usize) < self.tokens.len() {
            if self.tokens[select as usize].is_keyword("SELECT")
                && self.rewrite_struct_star_exclusion(select)?
            {
                self.output_names_handled = true;
                return Ok(true);
            }
            select += 1;
        }
        Ok(false)
    }

    pub(crate) fn struct_star_query_end(&mut self, select: i32) -> Res<i32> {
        let depth = self.parenthesis_depth(select)?;
        let mut i = select + 1;
        while (i as usize) < self.tokens.len() {
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_punct(")") {
                return Ok(i);
            }
            i += 1;
        }
        Ok(self.tokens.len() as i32)
    }

    pub(crate) fn select_follows_set_operator(&mut self, select: i32) -> bool {
        let mut position = self.significant_before(select);
        if position >= 0 && self.tokens[position as usize].is_punct("(") {
            return false;
        }
        while position >= 0 && self.tokens[position as usize].is_punct("(") {
            position = self.significant_before(position);
        }
        if position >= 0
            && (self.tokens[position as usize].is_keyword("ALL")
                || self.tokens[position as usize].is_keyword("DISTINCT"))
        {
            position = self.significant_before(position);
        }
        position >= 0
            && (self.tokens[position as usize].is_keyword("UNION")
                || self.tokens[position as usize].is_keyword("INTERSECT")
                || self.tokens[position as usize].is_keyword("EXCEPT"))
    }

    pub(crate) fn struct_star_set_operation_tail(
        &mut self,
        select: i32,
        tail_start: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<i32> {
        if !self.select_follows_set_operator(select) {
            return Ok(end);
        }
        let mut end = end;
        for keyword in ["ORDER", "LIMIT", "OFFSET"] {
            let mut clause =
                self.struct_star_clause_start(tail_start, end, query_depth, keyword)?;
            if clause < 0 {
                continue;
            }
            while clause > tail_start && self.tokens[clause as usize - 1].kind == Kind::Space {
                clause -= 1;
            }
            end = end.min(clause);
        }
        Ok(end)
    }

    pub(crate) fn struct_star_arm_end(
        &mut self,
        tail_start: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<i32> {
        for i in tail_start..end {
            if self.parenthesis_depth(i)? != query_depth || self.is_preceded_by_dot(i) {
                continue;
            }
            let token = self.tokens[i as usize].clone();
            if token.kind == Kind::Ident
                && (token.is_keyword("UNION")
                    || token.is_keyword("INTERSECT")
                    || token.is_keyword("EXCEPT"))
            {
                let mut arm_end = i;
                while arm_end > tail_start && self.tokens[arm_end as usize - 1].kind == Kind::Space
                {
                    arm_end -= 1;
                }
                return Ok(arm_end);
            }
        }
        Ok(end)
    }

    fn except_identifiers(
        &mut self,
        except_open: i32,
        except_close: i32,
        lower: bool,
    ) -> Vec<String> {
        let mut names = Vec::new();
        if except_open >= 0 {
            for token in self.significant_2(except_open + 1, except_close) {
                if is_ident_like(&token) {
                    let name = token.identifier_text();
                    names.push(if lower {
                        name.to_lowercase()
                    } else {
                        name.to_string()
                    });
                }
            }
        }
        names
    }

    pub(crate) fn rewrite_struct_star_exclusion(&mut self, select: i32) -> Res<bool> {
        let mut end = self.struct_star_query_end(select)?;
        let query_depth = self.parenthesis_depth(select)?;
        let Some(items) = self.select_items(select) else {
            return Ok(false);
        };
        let mut star_items = 0;
        let mut bare_star = false;
        for item in &items {
            if !self.expands_star(item) {
                continue;
            }
            star_items += 1;
            let star = self.projection_star_index(item);
            let dot = if star < 0 {
                -1
            } else {
                self.significant_before(star)
            };
            if dot < 0 || !self.tokens[dot as usize].is_punct(".") {
                bare_star = true;
            }
        }
        let tail_start = items.last().expect("NoSuchElementException")[1];
        if star_items > 1 {
            let sources = self.struct_star_sources(tail_start, end, query_depth)?;
            let select_stars = self.select_struct_stars(select, &items, &sources)?;
            if select_stars.iter().any(SelectStructStar::has_clause) {
                if bare_star {
                    return Err(self.unsupported_struct_star_exclusion());
                }
                return self.rewrite_multiple_struct_stars(
                    select,
                    end,
                    &items,
                    &select_stars,
                    &sources,
                    query_depth,
                );
            }
        }
        let mut target_item = -1;
        let mut target_star = -1;
        let mut target_dot = -1;
        let mut target_start = -1;
        let mut except_open = -1;
        let mut except_close = -1;
        let mut replace_open = -1;
        let mut replace_close = -1;
        let grouped_star = self.struct_star_groups_by_position(tail_start, end, query_depth)?;
        for (item_index, item) in items.iter().enumerate() {
            for star in item[0]..item[1] {
                if !self.tokens[star as usize].is_punct("*")
                    || self.inside_nested_query(star, select)
                {
                    continue;
                }
                let dot = self.significant_before(star);
                let last = if dot < 0 {
                    -1
                } else {
                    self.significant_before(dot)
                };
                let clause = self.next_significant(star + 1, item[1]);
                let except = clause >= 0 && self.tokens[clause as usize].is_keyword("EXCEPT");
                let replace = clause >= 0 && self.tokens[clause as usize].is_keyword("REPLACE");
                let plain_grouped = !except && !replace && clause < 0 && grouped_star;
                if dot < item[0]
                    || !self.tokens[dot as usize].is_punct(".")
                    || (!except && !replace && !plain_grouped)
                {
                    continue;
                }
                let mut open = -1;
                let mut close = -1;
                let mut item_end = star;
                let mut open_after_except = -1;
                let mut close_after_except = -1;
                if except || replace {
                    open = self.next_significant(clause + 1, item[1]);
                    if open < 0 || !self.tokens[open as usize].is_punct("(") {
                        continue;
                    }
                    close = self.matching_paren(open)?;
                    item_end = close;
                }
                if except {
                    let after = self.next_significant(close + 1, item[1]);
                    if after >= 0 && self.tokens[after as usize].is_keyword("REPLACE") {
                        open_after_except = self.next_significant(after + 1, item[1]);
                        if open_after_except < 0
                            || !self.tokens[open_after_except as usize].is_punct("(")
                        {
                            return Err(self.unsupported_struct_star_exclusion());
                        }
                        close_after_except = self.matching_paren(open_after_except)?;
                        item_end = close_after_except;
                    }
                }
                let expression_start = self.star_operand_start(last)?;
                let first = self.next_significant(item[0], item[1]);
                let bare_name = expression_start == last
                    && is_ident_like(&self.tokens[last as usize])
                    && !self.tokens[last as usize].identifier_text().contains('.');
                if bare_name {
                    continue;
                }
                if expression_start != first
                    || self.next_significant(item_end + 1, item[1]) >= 0
                    || target_item >= 0
                {
                    return Err(self.unsupported_struct_star_exclusion());
                }
                target_item = item_index as i32;
                target_star = star;
                target_dot = dot;
                target_start = expression_start;
                if except {
                    except_open = open;
                    except_close = close;
                }
                if replace {
                    replace_open = open;
                    replace_close = close;
                } else if open_after_except >= 0 {
                    replace_open = open_after_except;
                    replace_close = close_after_except;
                }
            }
        }
        if target_item < 0 {
            return Ok(false);
        }
        self.validate_aggregate_star_operand(select, target_start, target_dot)?;
        end = self.struct_star_arm_end(tail_start, end, query_depth)?;
        end = self.struct_star_set_operation_tail(select, tail_start, end, query_depth)?;
        if self.struct_star_aggregates(target_start, target_dot)?
            && replace_open < 0
            && (self.group_by_all_keyword(tail_start, end, query_depth)? >= 0
                || !self.has_group_by(tail_start, end, query_depth)?)
            && self.all_siblings_aggregate(&items, target_item)?
        {
            return self.rewrite_aggregate_struct_star(
                select,
                end,
                &items,
                target_item,
                target_star,
                target_start,
                target_dot,
                except_open,
                except_close,
                replace_open,
                tail_start,
                query_depth,
            );
        }
        if replace_open >= 0
            && self.has_group_by(tail_start, end, query_depth)?
            && self.struct_star_clause_start(tail_start, end, query_depth, "WINDOW")? < 0
            && !self.struct_star_aggregates(target_start, target_dot)?
            && self.replacement_has_aggregate(replace_open, replace_close)?
        {
            let grouped_fields = self.operand_fields(select, target_start, target_dot)?;
            let grouped_excluded: IndexSet<String> = self
                .except_identifiers(except_open, except_close, true)
                .into_iter()
                .collect();
            if let Some(grouped_fields) = grouped_fields {
                self.validate_grouped_star_lists(
                    &grouped_fields,
                    &grouped_excluded,
                    except_open,
                    except_close,
                    replace_open,
                    replace_close,
                )?;
                let grouped_replaced = self.replace_targets(replace_open, replace_close);
                if !grouped_fields.is_empty()
                    && grouped_fields
                        .iter()
                        .filter(|field| !grouped_excluded.contains(*field))
                        .all(|field| grouped_replaced.contains(field))
                {
                    return self.rewrite_grouped_struct_star_replacement(
                        select,
                        end,
                        &items,
                        target_item,
                        target_start,
                        target_dot,
                        except_open,
                        except_close,
                        replace_open,
                        replace_close,
                        tail_start,
                        query_depth,
                        &grouped_fields,
                    );
                }
            }
        }
        if self.struct_star_groups_by_position(tail_start, end, query_depth)? {
            return self.rewrite_struct_star_by_grouping_positions(
                select,
                end,
                &items,
                target_item,
                target_star,
                target_start,
                target_dot,
                except_open,
                except_close,
                replace_open,
                replace_close,
                tail_start,
                query_depth,
            );
        }
        let excluded_names: IndexSet<String> = self
            .except_identifiers(except_open, except_close, true)
            .into_iter()
            .collect();
        let replaced_names = self.replace_targets(replace_open, replace_close);
        let mut colliding_names = excluded_names.clone();
        colliding_names.extend(replaced_names.iter().cloned());
        let mut reserved_names = colliding_names.clone();
        let star_fields = self.operand_fields(select, target_start, target_dot)?;
        if let Some(star_fields) = &star_fields {
            reserved_names.extend(star_fields.iter().cloned());
        }
        let output_star_fields: Option<IndexSet<String>> =
            star_fields.as_ref().map(|star_fields| {
                star_fields
                    .iter()
                    .filter(|field| !excluded_names.contains(*field))
                    .cloned()
                    .collect()
            });
        let mut output_names: Vec<Option<String>> = Vec::new();
        for (item_index, item) in items.iter().enumerate() {
            if item_index as i32 == target_item {
                output_names.push(None);
                continue;
            }
            let output_name = self.output_name_text(item[0], item[1]);
            if self.expands_star(item) || output_name.is_none() {
                return Err(self.unsupported_struct_star_exclusion());
            }
            let output_name = output_name.expect("checked above");
            reserved_names.insert(output_name.to_lowercase());
            output_names.push(Some(output_name));
        }
        self.reserve_struct_star_names(select, end);
        self.struct_star_taken_names
            .extend(reserved_names.iter().cloned());
        reserved_names.extend(self.struct_star_taken_names.iter().cloned());
        for output_name in output_names.iter().flatten() {
            self.struct_star_taken_names
                .insert(output_name.to_lowercase());
        }
        let mut projection_aliases: IndexMap<i32, String> = IndexMap::new();
        let mut output_renames: Vec<String> = Vec::new();
        let mut output_taken_names: IndexSet<String> = replaced_names.clone();
        if let Some(star_fields) = &star_fields {
            output_taken_names.extend(star_fields.iter().cloned());
            for name in &excluded_names {
                output_taken_names.shift_remove(name);
            }
        }
        for name in output_names.iter().flatten() {
            output_taken_names.insert(name.to_lowercase());
        }
        let mut alias_number = 0;
        let mut claimed_names: IndexSet<String> = IndexSet::new();
        let mut renames_replaced_field = false;
        for item_index in 0..items.len() {
            let output_name = output_names[item_index].clone();
            if item_index as i32 == target_item {
                for replaced in self.replace_target_names(replace_open, replace_close) {
                    let key = replaced.to_lowercase();
                    if excluded_names.contains(&key) || claimed_names.insert(key) {
                        continue;
                    }
                    let rename_to = suffixed_name(&replaced, &mut output_taken_names);
                    self.struct_star_taken_names
                        .insert(rename_to.to_lowercase());
                    renames_replaced_field = true;
                    output_renames.push(format!(
                        "{} AS {}",
                        quote_ident(&replaced),
                        quote_ident(&rename_to)
                    ));
                }
                continue;
            }
            let Some(output_name) = output_name else {
                continue;
            };
            if !colliding_names.contains(&output_name.to_lowercase()) {
                continue;
            }
            let mut projection_alias;
            loop {
                projection_alias = format!("_floci_projection_{alias_number}");
                alias_number += 1;
                if !reserved_names.contains(&projection_alias.to_lowercase()) {
                    break;
                }
            }
            reserved_names.insert(projection_alias.to_lowercase());
            self.struct_star_taken_names
                .insert(projection_alias.to_lowercase());
            projection_aliases.insert(item_index as i32, projection_alias.clone());
            let mut rename_to = output_name.clone();
            if replaced_names.contains(&rename_to.to_lowercase())
                && !excluded_names.contains(&rename_to.to_lowercase())
                && !claimed_names.insert(rename_to.to_lowercase())
            {
                rename_to = suffixed_name(&rename_to, &mut output_taken_names);
                self.struct_star_taken_names
                    .insert(rename_to.to_lowercase());
            }
            output_renames.push(format!(
                "{} AS {}",
                quote_ident(&projection_alias),
                quote_ident(&rename_to)
            ));
        }
        let mut rename_targets: IndexMap<String, String> = IndexMap::new();
        for (item_index, output_name) in output_names.iter().enumerate() {
            if let Some(output_name) = output_name
                && let Some(alias) = projection_aliases.get(&(item_index as i32))
            {
                rename_targets.insert(output_name.to_lowercase(), alias.clone());
            }
        }
        let mut distinct = false;
        for i in (select + 1)..items[0][0] {
            distinct |= self.tokens[i as usize].is_keyword("DISTINCT");
        }
        let mut inner_names: Vec<Option<String>> = Vec::new();
        for (item_index, output_name) in output_names.iter().enumerate() {
            inner_names.push(match projection_aliases.get(&(item_index as i32)) {
                Some(alias) => Some(alias.clone()),
                None => output_name.clone(),
            });
        }
        let sources = self.struct_star_sources(tail_start, end, query_depth)?;
        let sibling_names: Vec<String> = output_names
            .iter()
            .map(|name| name.clone().unwrap_or_default())
            .collect();
        let written_output_names =
            written_output_names(&sibling_names, output_star_fields.as_ref(), target_item);
        let duplicate_safe_names = written_output_names.as_deref().map(big_query_output_names);
        if let (Some(duplicate_safe_names), Some(written)) =
            (&duplicate_safe_names, &written_output_names)
            && duplicate_safe_names != written
        {
            self.validate_generated_order_by_names(
                select,
                tail_start,
                end,
                query_depth,
                written,
                duplicate_safe_names,
                Some(&sources),
            )?;
        }
        let item_columns = self.item_columns(&items, &inner_names, target_item, -1);
        let mut source_references: IndexMap<String, SourceReference> = IndexMap::new();
        let mut struct_projections: IndexMap<String, StructProjection> = IndexMap::new();
        let star_output_order = self.order_names_star_output(
            tail_start,
            end,
            query_depth,
            star_fields.as_ref(),
            &excluded_names,
        )?;
        let tail = self.rewrite_struct_star_clauses(
            tail_start,
            end,
            query_depth,
            distinct || replace_open >= 0 || star_output_order,
            target_start,
            target_dot,
            replace_open,
            replace_close,
            &rename_targets,
            &sources,
            &item_columns,
            &mut source_references,
            &mut struct_projections,
            &replaced_names,
            output_star_fields.as_ref(),
            &inner_names,
        )?;
        end -= tail.removed;
        let mut replacement: Vec<Tok> = Vec::new();
        if replace_open >= 0 {
            replacement = self.struct_star_replacement(
                replace_open,
                replace_close,
                target_start,
                target_dot,
                &sources,
                &item_columns,
                &mut source_references,
                &mut struct_projections,
            )?;
        }
        let mut excluded = self.except_identifiers(except_open, except_close, false);
        excluded.extend(generated_aliases(&source_references));
        for projection in struct_projections.values() {
            excluded.push(projection.alias.clone());
        }
        let mut rewritten: Vec<Tok> = Vec::new();
        rewritten.extend(lex("SELECT")?);
        rewritten.extend(slice(&self.tokens, select + 1, items[0][0]));
        rewritten.push(Token::raw(" *"));
        if !excluded.is_empty() {
            let distinct_excluded: IndexSet<&String> = excluded.iter().collect();
            rewritten.push(Token::raw(format!(
                " EXCLUDE ({})",
                quoted_list(distinct_excluded.into_iter())
            )));
        }
        if replace_open >= 0 {
            rewritten.push(Token::raw(" REPLACE ("));
            rewritten.extend(replacement);
            rewritten.push(Token::raw(")"));
        }
        if !output_renames.is_empty() && !renames_replaced_field {
            rewritten.push(Token::raw(format!(
                " RENAME ({})",
                output_renames.join(", ")
            )));
        }
        let query_operand = self.is_query_operand(target_start, target_dot)?;
        let operand_alias = quote_ident(&self.struct_star_name("_floci_operand"));
        rewritten.extend(lex(" FROM (SELECT ")?);
        for (item_index, item) in items.iter().enumerate() {
            if item_index > 0 {
                rewritten.extend(lex(", ")?);
            }
            if item_index as i32 == target_item {
                if query_operand {
                    rewritten.push(Token::raw(format!("unnest({operand_alias})")));
                    continue;
                }
                rewritten.extend(lex("unnest(")?);
                rewritten.extend(slice(&self.tokens, target_start, target_dot));
                rewritten.extend(lex(")")?);
            } else if query_operand {
                rewritten.push(Token::raw(quote_ident(
                    inner_names[item_index]
                        .as_deref()
                        .expect("NullPointerException"),
                )));
            } else {
                rewritten.extend(
                    self.projected_item(
                        item,
                        projection_aliases.get(&(item_index as i32)).cloned(),
                    ),
                );
            }
        }
        if query_operand {
            for reference in source_references.values() {
                rewritten.push(Token::raw(format!(", {}", quote_ident(&reference.alias))));
            }
            for projection in struct_projections.values() {
                rewritten.push(Token::raw(format!(", {}", quote_ident(&projection.alias))));
            }
            rewritten.extend(lex(" FROM (SELECT ")?);
            for (item_index, item) in items.iter().enumerate() {
                if item_index > 0 {
                    rewritten.extend(lex(", ")?);
                }
                if item_index as i32 == target_item {
                    rewritten.extend(slice(&self.tokens, target_start, target_dot));
                    rewritten.push(Token::raw(format!(" AS {operand_alias}")));
                    continue;
                }
                rewritten.extend(
                    self.projected_item(
                        item,
                        projection_aliases.get(&(item_index as i32)).cloned(),
                    ),
                );
            }
        }
        for reference in source_references.values() {
            rewritten.push(Token::raw(format!(
                ", {} AS {}",
                reference.path(),
                quote_ident(&reference.alias)
            )));
        }
        for projection in struct_projections.values() {
            rewritten.push(Token::raw(", "));
            rewritten.extend(projection.tokens.iter().cloned());
            rewritten.push(Token::raw(format!(
                " AS {}",
                quote_ident(&projection.alias)
            )));
        }
        if query_operand
            || !source_references.is_empty()
            || !struct_projections.is_empty()
            || target_item == items.len() as i32 - 1
        {
            rewritten.extend(lex(" ")?);
        }
        rewritten.extend(without_trailing_space(&tail.inside));
        rewritten.extend(lex(if query_operand {
            ") AS `_floci_operand_source`) AS `_expanded`"
        } else {
            ") AS `_expanded`"
        })?);
        if !renames_replaced_field {
            rewritten = self.with_big_query_output_names(
                &rewritten,
                written_output_names.as_deref(),
                duplicate_safe_names.as_deref(),
            )?;
        }
        if !tail.outside.is_empty() {
            rewritten.push(Token::raw(" "));
            rewritten.extend(tail.outside.iter().cloned());
        }
        if renames_replaced_field {
            rewritten.insert(
                0,
                Token::raw(format!(
                    "SELECT * RENAME ({}) FROM (",
                    output_renames.join(", ")
                )),
            );
            let renamed = quote_ident(&self.struct_star_name("_floci_renamed"));
            rewritten.push(Token::raw(format!(") AS {renamed}")));
        }
        self.tokens.splice(select as usize..end as usize, rewritten);
        Ok(true)
    }

    fn projected_item(&mut self, item: &[i32], projection_alias: Option<String>) -> Vec<Tok> {
        let first = self.next_significant(item[0], item[1]);
        let Some(projection_alias) = projection_alias else {
            return slice(&self.tokens, first, item[1]);
        };
        let as_ = self.top_level_as(item[0], item[1]);
        let alias = if as_ >= 0 {
            as_
        } else {
            self.implicit_select_alias(item[0], item[1])
        };
        let mut expression_end = if alias >= 0 { alias } else { item[1] };
        while expression_end > first && self.tokens[expression_end as usize - 1].kind == Kind::Space
        {
            expression_end -= 1;
        }
        let mut out = slice(&self.tokens, first, expression_end);
        out.push(Token::raw(format!(
            " AS {} ",
            quote_ident(&projection_alias)
        )));
        out
    }

    pub(crate) fn replacement_has_aggregate(&mut self, open: i32, close: i32) -> Res<bool> {
        for range in self.replace_entry_ranges(open + 1, close) {
            let as_ = self.top_level_as(range[0], range[1]);
            if self.struct_star_aggregates(range[0], if as_ < 0 { range[1] } else { as_ })? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn struct_star_clause_start(
        &mut self,
        start: i32,
        end: i32,
        query_depth: i32,
        keyword: &str,
    ) -> Res<i32> {
        for i in start..end {
            if self.parenthesis_depth(i)? == query_depth
                && self.tokens[i as usize].is_keyword(keyword)
                && !self.is_preceded_by_dot(i)
                && self.starts_struct_star_clause(i)
            {
                return Ok(i);
            }
        }
        Ok(-1)
    }

    pub(crate) fn validate_grouped_star_lists(
        &mut self,
        fields: &IndexSet<String>,
        excluded: &IndexSet<String>,
        except_open: i32,
        except_close: i32,
        replace_open: i32,
        replace_close: i32,
    ) -> Res<()> {
        for name in self.except_identifiers(except_open, except_close, false) {
            if !fields.contains(&name.to_lowercase()) {
                return Err(invalid_query(format!(
                    "Column {name} in SELECT * EXCEPT list does not exist"
                )));
            }
        }
        for target in self.replace_target_names(replace_open, replace_close) {
            let key = target.to_lowercase();
            if !fields.contains(&key) {
                return Err(invalid_query(format!(
                    "Column {target} in SELECT * REPLACE list does not exist"
                )));
            }
            if excluded.contains(&key) {
                return Err(invalid_query(format!(
                    "Column {target} cannot occur in both SELECT * EXCEPT and REPLACE"
                )));
            }
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn rewrite_grouped_struct_star_replacement(
        &mut self,
        select: i32,
        end: i32,
        items: &[Vec<i32>],
        target_item: i32,
        target_start: i32,
        target_dot: i32,
        except_open: i32,
        except_close: i32,
        replace_open: i32,
        replace_close: i32,
        tail_start: i32,
        query_depth: i32,
        fields: &IndexSet<String>,
    ) -> Res<bool> {
        let mut from = -1;
        for i in tail_start..end {
            if self.parenthesis_depth(i)? == query_depth && self.is_from_clause(i) {
                from = i;
                break;
            }
        }
        if from < 0 {
            return Ok(false);
        }
        let except_names = self.except_identifiers(except_open, except_close, false);
        let excluded: IndexSet<String> = except_names
            .iter()
            .map(|name| name.to_lowercase())
            .collect();
        let targets = self.replace_target_names(replace_open, replace_close);
        let mut written_by_field: IndexMap<String, String> = IndexMap::new();
        for target in &targets {
            let key = target.to_lowercase();
            if !fields.contains(&key) {
                return Err(invalid_query(format!(
                    "Column {target} in SELECT * REPLACE list does not exist"
                )));
            }
            if excluded.contains(&key) {
                return Err(invalid_query(format!(
                    "Column {target} cannot occur in both SELECT * EXCEPT and REPLACE"
                )));
            }
            written_by_field.insert(key, target.clone());
        }
        for name in &except_names {
            if !fields.contains(&name.to_lowercase()) {
                return Err(invalid_query(format!(
                    "Column {name} in SELECT * EXCEPT list does not exist"
                )));
            }
        }
        self.reserve_struct_star_names(select, end);
        let star_alias = self.struct_star_name("_floci_star");
        let star_fields_alias = self.struct_star_name("_floci_star_fields");
        let group_alias = self.struct_star_name("_floci_group");
        let renamed_alias = self.struct_star_name("_floci_renamed_groups");
        let mut helper_aliases = Vec::new();
        for index in 0..targets.len() {
            helper_aliases.push(self.struct_star_name(&format!("_floci_replacement_{index}")));
        }
        let mut reserved: IndexSet<String> = self.struct_star_taken_names.clone();
        for field in fields {
            if !excluded.contains(field) {
                reserved.insert(field.clone());
            }
        }
        for item in items {
            if let Some(name) = self.output_name_text(item[0], item[1]) {
                reserved.insert(name.to_lowercase());
            }
        }
        let mut claimed: IndexSet<String> = IndexSet::new();
        let mut projections: IndexMap<i32, String> = IndexMap::new();
        let mut renames: Vec<String> = Vec::new();
        for (index, item) in items.iter().enumerate() {
            if index as i32 == target_item {
                for field in fields {
                    if excluded.contains(field) {
                        continue;
                    }
                    if claimed.insert(field.clone()) {
                        continue;
                    }
                    let written = written_by_field
                        .get(field)
                        .cloned()
                        .unwrap_or_else(|| field.clone());
                    let renamed = suffixed_name(&written, &mut reserved);
                    claimed.insert(renamed.to_lowercase());
                    renames.push(format!(
                        "{} AS {}",
                        quote_ident(&written),
                        quote_ident(&renamed)
                    ));
                }
                continue;
            }
            let Some(name) = self.output_name_text(item[0], item[1]) else {
                return Err(self.unsupported_struct_star_exclusion());
            };
            let key = name.to_lowercase();
            let taken = claimed.contains(&key);
            let mut final_name = name.clone();
            if taken {
                final_name = suffixed_name(&name, &mut reserved);
                claimed.insert(final_name.to_lowercase());
            } else {
                claimed.insert(key.clone());
            }
            if taken || written_by_field.contains_key(&key) {
                let projection = self.struct_star_name(&format!("_floci_projection_{index}"));
                renames.push(format!(
                    "{} AS {}",
                    quote_ident(&projection),
                    quote_ident(&final_name)
                ));
                projections.insert(index as i32, projection);
            }
        }
        let from_end = self.struct_star_from_end(from, end, query_depth)?;
        let mut outside = end;
        for keyword in ["QUALIFY", "ORDER", "LIMIT", "OFFSET"] {
            let clause = self.struct_star_clause_start(from_end, end, query_depth, keyword)?;
            if clause >= 0 {
                outside = outside.min(clause);
            }
        }

        let grouped_tail = self.rewrite_grouped_tail_aggregates(
            outside,
            end,
            replace_open,
            replace_close,
            &helper_aliases,
        )?;
        let mut inner: Vec<Tok> = Vec::new();
        inner.extend(lex("SELECT")?);
        for (index, item) in items.iter().enumerate() {
            inner.push(Token::raw(if index == 0 { " " } else { ", " }));
            if index as i32 == target_item {
                inner.extend(lex("ANY_VALUE(")?);
                inner.extend(slice(&self.tokens, target_start, target_dot));
                inner.extend(lex(")")?);
                inner.push(Token::raw(format!(" AS {}", quote_ident(&star_alias))));
                continue;
            }
            if let Some(projection) = projections.get(&(index as i32)).cloned() {
                inner.extend(self.select_expression_tokens(item));
                inner.push(Token::raw(format!(" AS {}", quote_ident(&projection))));
            } else {
                let first = self.next_significant(item[0], item[1]);
                inner.extend(slice(&self.tokens, first, item[1]));
            }
        }
        let mut helper = 0;
        for range in self.replace_entry_ranges(replace_open + 1, replace_close) {
            let as_ = self.top_level_as(range[0], range[1]);
            if as_ < 0 || helper >= helper_aliases.len() {
                return Ok(false);
            }
            inner.push(Token::raw(", "));
            inner.extend(without_leading_space(&without_trailing_space(&slice(
                &self.tokens,
                range[0],
                as_,
            ))));
            inner.push(Token::raw(format!(
                " AS {}",
                quote_ident(&helper_aliases[helper])
            )));
            helper += 1;
        }
        for extra in &grouped_tail.helpers {
            inner.push(Token::raw(", "));
            inner.extend(extra.expression.iter().cloned());
            inner.push(Token::raw(format!(" AS {}", quote_ident(&extra.alias))));
        }
        let surviving_fields = fields
            .iter()
            .filter(|field| !excluded.contains(*field))
            .count() as i32;
        let Some(inner_tail) = self.rewrite_grouped_inner_tail(
            from_end,
            outside,
            query_depth,
            target_item + 1,
            surviving_fields,
            &targets,
            &helper_aliases,
        )?
        else {
            return Ok(false);
        };
        inner.push(Token::raw(" "));
        inner.extend(slice(&self.tokens, from, from_end));
        inner.extend(without_trailing_space(&inner_tail));

        let mut outer: Vec<Tok> = Vec::new();
        outer.extend(lex("SELECT")?);
        outer.extend(slice(&self.tokens, select + 1, items[0][0]));
        for (index, item) in items.iter().enumerate() {
            outer.push(Token::raw(if index == 0 { " " } else { ", " }));
            if index as i32 == target_item {
                outer.push(Token::raw(format!("{}.*", quote_ident(&star_fields_alias))));
                if !except_names.is_empty() {
                    outer.push(Token::raw(format!(
                        " EXCLUDE ({})",
                        quoted_list(except_names.iter())
                    )));
                }
                let mut replacements = Vec::new();
                for (replace_index, target) in targets.iter().enumerate() {
                    replacements.push(format!(
                        "{} AS {}",
                        quote_ident(&helper_aliases[replace_index]),
                        quote_ident(target)
                    ));
                }
                outer.push(Token::raw(format!(
                    " REPLACE ({})",
                    replacements.join(", ")
                )));
                continue;
            }
            let reference = match projections.get(&(index as i32)) {
                Some(projection) => projection.clone(),
                None => self
                    .output_name_text(item[0], item[1])
                    .expect("NullPointerException"),
            };
            outer.push(Token::raw(quote_ident(&reference)));
        }
        let mut helper_columns: Vec<String> = Vec::new();
        if !renames.is_empty() {
            helper_columns.extend(helper_aliases.iter().cloned());
            for extra in &grouped_tail.helpers {
                if !helper_columns.contains(&extra.alias) {
                    helper_columns.push(extra.alias.clone());
                }
            }
            for helper_column in &helper_columns {
                outer.push(Token::raw(format!(
                    ", {}.{}",
                    quote_ident(&group_alias),
                    quote_ident(helper_column)
                )));
            }
        }
        outer.extend(lex(" FROM (")?);
        outer.extend(inner);
        outer.extend(lex(") AS")?);
        outer.push(Token::raw(format!(
            " {}, (SELECT unnest({}.{})) AS {}",
            quote_ident(&group_alias),
            quote_ident(&group_alias),
            quote_ident(&star_alias),
            quote_ident(&star_fields_alias)
        )));

        let mut rewritten = outer;
        if !renames.is_empty() {
            let outer = rewritten;
            rewritten = Vec::new();
            rewritten.extend(lex("SELECT *")?);
            if !helper_columns.is_empty() {
                rewritten.push(Token::raw(format!(
                    " EXCLUDE ({})",
                    quoted_list(helper_columns.iter())
                )));
            }
            rewritten.extend(lex(" RENAME (")?);
            rewritten.push(Token::raw(renames.join(", ")));
            rewritten.extend(lex(") FROM (")?);
            rewritten.extend(outer);
            rewritten.extend(lex(&format!(") AS `{renamed_alias}`"))?);
        }
        if outside < end {
            rewritten.push(Token::raw(" "));
            rewritten.extend(without_leading_space(&grouped_tail.tokens));
        }
        self.tokens.splice(select as usize..end as usize, rewritten);
        Ok(true)
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn rewrite_grouped_inner_tail(
        &mut self,
        start: i32,
        end: i32,
        query_depth: i32,
        star_start: i32,
        surviving_fields: i32,
        targets: &[String],
        helpers: &[String],
    ) -> Res<Option<Vec<Tok>>> {
        let mut tail = slice(&self.tokens, start, end);
        let group = self.struct_star_clause_start(start, end, query_depth, "GROUP")?;
        if group >= 0 {
            let by = self.next_significant(group + 1, end);
            let mut clause_end = end;
            for i in (by + 1)..end {
                if self.parenthesis_depth(i)? == query_depth && self.starts_struct_star_clause(i) {
                    clause_end = i;
                    break;
                }
            }
            if by >= 0 {
                for range in self.top_level_ranges(by + 1, clause_end, query_depth)? {
                    if !self.is_column_position(range[0], range[1]) {
                        continue;
                    }
                    let position = self.next_significant(range[0], range[1]);
                    let original: i32 = self.tokens[position as usize]
                        .text
                        .parse()
                        .expect("NumberFormatException");
                    let mut mapped = original;
                    if original >= star_start {
                        if original < star_start + surviving_fields {
                            return Ok(None);
                        }
                        mapped = original - surviving_fields + 1;
                    }
                    if mapped != original {
                        tail[(position - start) as usize] =
                            Token::new(Kind::Number, mapped.to_string(), None);
                    }
                }
            }
        }
        let having = self.struct_star_clause_start(start, end, query_depth, "HAVING")?;
        if having < 0 {
            return Ok(Some(tail));
        }
        let mut alias_by_target: IndexMap<String, String> = IndexMap::new();
        for (target, helper) in targets.iter().zip(helpers) {
            alias_by_target.insert(target.to_lowercase(), helper.clone());
        }
        let condition_start = self.next_significant(having + 1, end);
        let mut condition_end = end;
        for keyword in ["QUALIFY", "ORDER", "LIMIT", "OFFSET", "WINDOW"] {
            let clause = self.struct_star_clause_start(having + 1, end, query_depth, keyword)?;
            if clause >= 0 {
                condition_end = condition_end.min(clause);
            }
        }
        if condition_start < 0 {
            return Ok(Some(tail));
        }
        let nested = self.nested_query_positions(condition_start, condition_end)?;
        for i in condition_start..condition_end {
            if nested[i as usize] {
                continue;
            }
            let token = tail[(i - start) as usize].clone();
            if !is_ident_like(&token) {
                continue;
            }
            let mut previous = i - 1;
            while previous >= start && self.tokens[previous as usize].kind == Kind::Space {
                previous -= 1;
            }
            if previous >= 0 && self.tokens[previous as usize].is_punct(".") {
                continue;
            }
            let next = self.next_significant(i + 1, condition_end);
            if next >= 0
                && (self.tokens[next as usize].is_punct("(")
                    || self.tokens[next as usize].is_punct("."))
            {
                continue;
            }
            if let Some(helper) = alias_by_target.get(&token.identifier_text().to_lowercase()) {
                tail[(i - start) as usize] = Token::raw(quote_ident(helper));
            }
        }
        Ok(Some(tail))
    }

    pub(crate) fn rewrite_grouped_tail_aggregates(
        &mut self,
        start: i32,
        end: i32,
        replace_open: i32,
        replace_close: i32,
        replace_helpers: &[String],
    ) -> Res<GroupedTail> {
        let tail = slice(&self.tokens, start, end);
        let mut helpers: Vec<ExtraHelper> = Vec::new();
        if start >= end {
            return Ok(GroupedTail {
                tokens: tail,
                helpers,
            });
        }
        let mut helper_by_expression: IndexMap<String, String> = IndexMap::new();
        if replace_open >= 0 {
            let ranges = self.replace_entry_ranges(replace_open + 1, replace_close);
            for (range, replace_helper) in ranges.iter().zip(replace_helpers) {
                let as_ = self.top_level_as(range[0], range[1]);
                let expression_end = if as_ < 0 { range[1] } else { as_ };
                if self.struct_star_aggregates(range[0], expression_end)? {
                    let key = self.expression_key(range[0], expression_end);
                    helper_by_expression.insert(key, replace_helper.clone());
                }
            }
        }
        let nested = self.nested_query_positions(start, end)?;
        let mut span_end: IndexMap<i32, i32> = IndexMap::new();
        let mut span_helper: IndexMap<i32, String> = IndexMap::new();
        let mut i = start;
        while i < end {
            if nested[i as usize] {
                i += 1;
                continue;
            }
            if self.tokens[i as usize].kind != Kind::Ident || self.is_preceded_by_dot(i) {
                i += 1;
                continue;
            }
            let open = self.aggregate_call_open(i, end);
            if open < 0 {
                i += 1;
                continue;
            }
            let close = self.matching_paren(open)?;
            let after = self.next_significant(close + 1, end);
            if after >= 0 && self.tokens[after as usize].is_keyword("OVER") {
                i = close + 1;
                continue;
            }
            let key = self.expression_key(i, close + 1);
            let helper = match helper_by_expression.get(&key) {
                Some(helper) => helper.clone(),
                None => {
                    let helper =
                        self.struct_star_name(&format!("_floci_aggregate_{}", helpers.len()));
                    helpers.push(ExtraHelper {
                        alias: helper.clone(),
                        expression: slice(&self.tokens, i, close + 1),
                    });
                    helper_by_expression.insert(key, helper.clone());
                    helper
                }
            };
            span_end.insert(i, close);
            span_helper.insert(i, helper);
            i = close + 1;
        }
        if span_end.is_empty() {
            return Ok(GroupedTail {
                tokens: tail,
                helpers,
            });
        }
        let mut out: Vec<Tok> = Vec::new();
        let mut index = start;
        while index < end {
            if let Some(&last) = span_end.get(&index) {
                out.push(Token::raw(quote_ident(
                    span_helper.get(&index).expect("NullPointerException"),
                )));
                index = last + 1;
                continue;
            }
            out.push(self.tokens[index as usize].clone());
            index += 1;
        }
        Ok(GroupedTail {
            tokens: out,
            helpers,
        })
    }

    pub(crate) fn expression_key(&mut self, start: i32, end: i32) -> String {
        let mut key = String::new();
        for token in self.significant_2(start, end) {
            if is_ident_like(&token) {
                key.push_str(&token.identifier_text().to_lowercase());
            } else {
                key.push_str(&token.text);
            }
            key.push('|');
        }
        key
    }

    pub(crate) fn rewrite_multiple_struct_stars(
        &mut self,
        select: i32,
        end: i32,
        items: &[Vec<i32>],
        stars: &[SelectStructStar],
        sources: &StructStarSources,
        query_depth: i32,
    ) -> Res<bool> {
        let tail_start = items.last().expect("NoSuchElementException")[1];
        let mut end = self.struct_star_arm_end(tail_start, end, query_depth)?;
        end = self.struct_star_set_operation_tail(select, tail_start, end, query_depth)?;
        let mut from = -1;
        for i in tail_start..end {
            if self.parenthesis_depth(i)? == query_depth && self.is_from_clause(i) {
                from = i;
                break;
            }
        }
        self.reserve_struct_star_names(select, end);
        let mut reserved: IndexSet<String> = self.struct_star_taken_names.clone();
        let mut stars_by_item: IndexMap<i32, SelectStructStar> = IndexMap::new();
        for star in stars {
            stars_by_item.insert(star.item_index, star.clone());
            if let Some(fields) = &star.fields {
                for field in fields {
                    if !star.excluded_fields.contains(field) {
                        reserved.insert(field.clone());
                    }
                }
            }
        }
        for (index, item) in items.iter().enumerate() {
            if stars_by_item.contains_key(&(index as i32)) {
                continue;
            }
            if let Some(name) = self.output_name_text(item[0], item[1]) {
                reserved.insert(name.to_lowercase());
            }
        }
        let from_end = if from >= 0 {
            self.struct_star_from_end(from, end, query_depth)?
        } else {
            self.struct_star_clause_boundary(tail_start, end, query_depth)?
        };
        self.replace_multi_star_group_by_all(from_end, end, query_depth, items, &stars_by_item)?;
        let mut claimed: IndexSet<String> = IndexSet::new();
        let mut output_items: Vec<Vec<Tok>> = Vec::new();
        let mut star_aliases: IndexMap<i32, String> = IndexMap::new();
        let mut star_renames: IndexMap<i32, IndexMap<String, String>> = IndexMap::new();
        for (index, item) in items.iter().enumerate() {
            if let Some(star) = stars_by_item.get(&(index as i32)) {
                let alias = self.struct_star_name(&format!("_floci_star_{index}"));
                star_aliases.insert(index as i32, alias.clone());
                let mut renames: IndexMap<String, String> = IndexMap::new();
                let expanded = self.render_expanded_star(
                    select,
                    star,
                    &alias,
                    sources,
                    &mut claimed,
                    &mut reserved,
                    &mut renames,
                )?;
                star_renames.insert(index as i32, renames);
                output_items.push(expanded);
                continue;
            }
            let first = self.next_significant(item[0], item[1]);
            let Some(name) = self.output_name_text(item[0], item[1]) else {
                output_items.push(without_trailing_space(&slice(&self.tokens, first, item[1])));
                continue;
            };
            let key = name.to_lowercase();
            if !claimed.insert(key) {
                let renamed = suffixed_name(&name, &mut reserved);
                claimed.insert(renamed.to_lowercase());
                output_items.push(self.render_renamed_item(item, &renamed));
                continue;
            }
            output_items.push(without_trailing_space(&slice(&self.tokens, first, item[1])));
        }
        let mut derived_sources: Vec<Vec<Tok>> = Vec::new();
        for index in 0..items.len() {
            let Some(star) = stars_by_item.get(&(index as i32)).cloned() else {
                continue;
            };
            let mut expansion: Vec<Tok> = Vec::new();
            expansion.extend(lex("SELECT unnest(")?);
            if self.is_query_operand(star.operand_start, star.dot)? {
                let operand_alias = self.struct_star_name(&format!("_floci_operand_{index}"));
                let source_alias = self.struct_star_name(&format!("_floci_operand_source_{index}"));
                let mut operand: Vec<Tok> = Vec::new();
                operand.extend(lex("(SELECT ")?);
                operand.extend(slice(&self.tokens, star.operand_start, star.dot));
                operand.extend(lex(&format!(" AS `{operand_alias}`) AS `{source_alias}`"))?);
                derived_sources.push(operand);
                expansion.push(Token::raw(format!(
                    "{}.{}",
                    quote_ident(&source_alias),
                    quote_ident(&operand_alias)
                )));
            } else {
                expansion.extend(slice(&self.tokens, star.operand_start, star.dot));
            }
            expansion.extend(lex(")")?);
            let rename_fields = star_renames
                .get(&(index as i32))
                .cloned()
                .expect("NullPointerException");
            let star_alias = star_aliases
                .get(&(index as i32))
                .cloned()
                .expect("NullPointerException");
            let mut source: Vec<Tok> = Vec::new();
            if !rename_fields.is_empty() {
                source.extend(lex("(SELECT * RENAME (")?);
                source.push(Token::raw(self.star_rename_list(&star, &rename_fields)));
                source.extend(lex(") FROM (")?);
                source.extend(expansion);
                source.extend(lex(&format!(")) AS `{star_alias}`"))?);
            } else {
                source.extend(lex("(")?);
                source.extend(expansion);
                source.extend(lex(&format!(") AS `{star_alias}`"))?);
            }
            derived_sources.push(source);
        }
        let mut from_tokens: Vec<Tok> = Vec::new();
        if from >= 0 {
            from_tokens.extend(slice(&self.tokens, from, from_end));
            for source in &derived_sources {
                from_tokens.extend(lex(", ")?);
                from_tokens.extend(source.iter().cloned());
            }
        } else {
            from_tokens.extend(lex("FROM ")?);
            for (index, source) in derived_sources.iter().enumerate() {
                if index > 0 {
                    from_tokens.extend(lex(", ")?);
                }
                from_tokens.extend(source.iter().cloned());
            }
        }
        if !derived_sources.is_empty() {
            from_tokens.push(Token::raw(" "));
        }
        let mut rewritten: Vec<Tok> = Vec::new();
        rewritten.extend(lex("SELECT")?);
        rewritten.extend(slice(&self.tokens, select + 1, items[0][0]));
        for (index, output_item) in output_items.iter().enumerate() {
            rewritten.push(Token::raw(if index == 0 { " " } else { ", " }));
            rewritten.extend(without_trailing_space(output_item));
        }
        rewritten.push(Token::raw(" "));
        rewritten.extend(from_tokens);
        self.tokens
            .splice(select as usize..from_end as usize, rewritten);
        Ok(true)
    }

    pub(crate) fn replace_multi_star_group_by_all(
        &mut self,
        from_end: i32,
        end: i32,
        query_depth: i32,
        items: &[Vec<i32>],
        stars_by_item: &IndexMap<i32, SelectStructStar>,
    ) -> Res<()> {
        let group = self.group_by_all_keyword(from_end, end, query_depth)?;
        if group < 0 || self.struct_star_qualify_start(from_end, end, query_depth)? < 0 {
            return Ok(());
        }
        let mut positions: Vec<i32> = Vec::new();
        let mut position = 1;
        for (index, item) in items.iter().enumerate() {
            if let Some(star) = stars_by_item.get(&(index as i32)) {
                let Some(fields) = &star.fields else {
                    return Ok(());
                };
                let count = fields
                    .iter()
                    .filter(|field| !star.excluded_fields.contains(*field))
                    .count() as i32;
                if count == 0 {
                    return Ok(());
                }
                for offset in 0..count {
                    positions.push(position + offset);
                }
                position += count;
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
            if !self.struct_star_aggregates(first, expression_end)?
                && !self.has_window_expression(item[0], expression_end)?
            {
                positions.push(position);
            }
            position += 1;
        }
        let by = self.next_significant(group + 1, end);
        let all = if by < 0 {
            -1
        } else {
            self.next_significant(by + 1, end)
        };
        if all >= 0 {
            self.tokens[all as usize] = Token::raw(
                positions
                    .iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        Ok(())
    }

    pub(crate) fn select_struct_stars(
        &mut self,
        select: i32,
        items: &[Vec<i32>],
        sources: &StructStarSources,
    ) -> Res<Vec<SelectStructStar>> {
        let mut stars = Vec::new();
        for (item_index, item) in items.iter().enumerate() {
            for star in item[0]..item[1] {
                if !self.tokens[star as usize].is_punct("*")
                    || self.inside_nested_query(star, select)
                {
                    continue;
                }
                let dot = self.significant_before(star);
                let last = if dot < 0 {
                    -1
                } else {
                    self.significant_before(dot)
                };
                if dot < item[0] || !self.tokens[dot as usize].is_punct(".") || last < 0 {
                    continue;
                }
                let operand_start = self.star_operand_start(last)?;
                let fields;
                let bare_name = operand_start == last
                    && is_ident_like(&self.tokens[last as usize])
                    && !self.tokens[last as usize].identifier_text().contains('.');
                if bare_name {
                    let name = self.tokens[last as usize].identifier_text().to_lowercase();
                    if sources.aliases.contains(&name) {
                        continue;
                    }
                    fields = self.operand_fields(select, operand_start, dot)?;
                    if fields.is_none() {
                        continue;
                    }
                } else {
                    let mut operand_fields = self.operand_fields(select, operand_start, dot)?;
                    if operand_fields.is_none() && self.is_query_operand(operand_start, dot)? {
                        operand_fields = self.struct_literal_fields_in_query(operand_start, dot)?;
                    }
                    fields = operand_fields;
                }
                let mut except_open = -1;
                let mut except_close = -1;
                let mut replace_open = -1;
                let mut replace_close = -1;
                let clause = self.next_significant(star + 1, item[1]);
                if clause >= 0 && self.tokens[clause as usize].is_keyword("EXCEPT") {
                    let open = self.next_significant(clause + 1, item[1]);
                    if open < 0 || !self.tokens[open as usize].is_punct("(") {
                        continue;
                    }
                    except_open = open;
                    except_close = self.matching_paren(open)?;
                    let after = self.next_significant(except_close + 1, item[1]);
                    if after >= 0 && self.tokens[after as usize].is_keyword("REPLACE") {
                        let replace_start = self.next_significant(after + 1, item[1]);
                        if replace_start < 0 || !self.tokens[replace_start as usize].is_punct("(") {
                            continue;
                        }
                        replace_open = replace_start;
                        replace_close = self.matching_paren(replace_start)?;
                    }
                } else if clause >= 0 && self.tokens[clause as usize].is_keyword("REPLACE") {
                    let open = self.next_significant(clause + 1, item[1]);
                    if open < 0 || !self.tokens[open as usize].is_punct("(") {
                        continue;
                    }
                    replace_open = open;
                    replace_close = self.matching_paren(open)?;
                }
                let except_names = self.except_identifiers(except_open, except_close, false);
                let excluded_fields: IndexSet<String> = except_names
                    .iter()
                    .map(|name| name.to_lowercase())
                    .collect();
                self.validate_aggregate_star_operand(select, operand_start, dot)?;
                let replaced_fields = self.replace_targets(replace_open, replace_close);
                stars.push(SelectStructStar {
                    item_index: item_index as i32,
                    operand_start,
                    dot,
                    except_open,
                    except_close,
                    except_names,
                    excluded_fields,
                    replace_open,
                    replace_close,
                    replaced_fields,
                    fields,
                });
                break;
            }
        }
        Ok(stars)
    }

    pub(crate) fn projection_star_index(&mut self, item: &[i32]) -> i32 {
        for i in item[0]..item[1] {
            if !self.tokens[i as usize].is_punct("*") {
                continue;
            }
            let next = self.next_significant(i + 1, item[1]);
            if next < 0
                || self.tokens[next as usize].is_keyword("EXCEPT")
                || self.tokens[next as usize].is_keyword("REPLACE")
            {
                return i;
            }
        }
        -1
    }

    pub(crate) fn struct_star_from_end(
        &mut self,
        from: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<i32> {
        for i in (from + 1)..end {
            if self.parenthesis_depth(i)? == query_depth && self.starts_struct_star_clause(i) {
                return Ok(i);
            }
        }
        Ok(end)
    }

    pub(crate) fn struct_star_clause_boundary(
        &mut self,
        start: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<i32> {
        for i in start..end {
            if self.parenthesis_depth(i)? == query_depth && self.starts_struct_star_clause(i) {
                return Ok(i);
            }
        }
        Ok(end)
    }

    pub(crate) fn struct_literal_fields_in_query(
        &mut self,
        start: i32,
        end: i32,
    ) -> Res<Option<IndexSet<String>>> {
        for i in start..end {
            if !self.tokens[i as usize].is_keyword("STRUCT") {
                continue;
            }
            let open = self.next_significant(i + 1, end);
            if open < 0 || !self.tokens[open as usize].is_punct("(") {
                continue;
            }
            let close = self.matching_paren(open)?;
            if let Some(fields) = self.struct_literal_fields_2(i, close + 1)? {
                return Ok(Some(fields));
            }
        }
        Ok(None)
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn render_expanded_star(
        &mut self,
        select: i32,
        star: &SelectStructStar,
        alias: &str,
        sources: &StructStarSources,
        claimed: &mut IndexSet<String>,
        reserved: &mut IndexSet<String>,
        renamed_fields: &mut IndexMap<String, String>,
    ) -> Res<Vec<Tok>> {
        self.validate_star_lists(star)?;
        let mut out: Vec<Tok> = Vec::new();
        out.push(Token::raw(format!("{}.*", quote_ident(alias))));
        if star.except_open >= 0 && !star.except_names.is_empty() {
            out.push(Token::raw(format!(
                " EXCLUDE ({})",
                quoted_list(star.except_names.iter())
            )));
        }
        if let Some(fields) = &star.fields {
            for field in fields {
                if star.excluded_fields.contains(field) {
                    continue;
                }
                if claimed.insert(field.clone()) {
                    continue;
                }
                let renamed = suffixed_name(field, reserved);
                claimed.insert(renamed.to_lowercase());
                renamed_fields.insert(field.clone(), renamed);
            }
        }
        if star.replace_open >= 0 {
            out.push(Token::raw(" REPLACE ("));
            out.extend(self.qualify_replacement_names(
                star.replace_open + 1,
                star.replace_close,
                select,
                sources,
                false,
                renamed_fields,
            )?);
            out.push(Token::raw(")"));
        }
        Ok(out)
    }

    pub(crate) fn star_rename_list(
        &mut self,
        star: &SelectStructStar,
        renamed_fields: &IndexMap<String, String>,
    ) -> String {
        let mut written: IndexMap<String, String> = IndexMap::new();
        for target in self.replace_target_names(star.replace_open, star.replace_close) {
            written.insert(target.to_lowercase(), target);
        }
        renamed_fields
            .iter()
            .map(|(key, value)| {
                format!(
                    "{} AS {}",
                    quote_ident(written.get(key).unwrap_or(key)),
                    quote_ident(value)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(crate) fn validate_star_lists(&mut self, star: &SelectStructStar) -> Res<()> {
        let Some(fields) = &star.fields else {
            return Ok(());
        };
        for name in &star.except_names {
            if !fields.contains(&name.to_lowercase()) {
                return Err(invalid_query(format!(
                    "Column {name} in SELECT * EXCEPT list does not exist"
                )));
            }
        }
        for target in self.replace_target_names(star.replace_open, star.replace_close) {
            let key = target.to_lowercase();
            if !fields.contains(&key) {
                return Err(invalid_query(format!(
                    "Column {target} in SELECT * REPLACE list does not exist"
                )));
            }
            if star.excluded_fields.contains(&key) {
                return Err(invalid_query(format!(
                    "Column {target} cannot occur in both SELECT * EXCEPT and REPLACE"
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn render_renamed_item(&mut self, item: &[i32], name: &str) -> Vec<Tok> {
        let mut out = self.select_expression_tokens(item);
        out.push(Token::raw(format!(" AS {}", quote_ident(name))));
        out
    }

    pub(crate) fn select_expression_tokens(&mut self, item: &[i32]) -> Vec<Tok> {
        let first = self.next_significant(item[0], item[1]);
        let as_ = self.top_level_as(item[0], item[1]);
        let mut last = item[1] - 1;
        while last >= item[0] && self.tokens[last as usize].kind == Kind::Space {
            last -= 1;
        }
        let mut expression_end = item[1];
        if as_ >= 0 {
            expression_end = as_;
        } else if last >= 0 && self.tokens[last as usize].kind == Kind::Raw {
            let text = jtrim(&self.tokens[last as usize].text).to_string();
            if jlen(&text) >= 3 && equals_ignore_case(&jsub(&text, 0, 3), "AS ") {
                expression_end = last;
            }
        }
        without_trailing_space(&slice(&self.tokens, first, expression_end))
    }

    pub(crate) fn qualify_replacement_names(
        &mut self,
        start: i32,
        close: i32,
        select: i32,
        sources: &StructStarSources,
        nested: bool,
        renamed_fields: &IndexMap<String, String>,
    ) -> Res<Vec<Tok>> {
        let mut target_aliases: IndexSet<i32> = IndexSet::new();
        if !renamed_fields.is_empty() {
            for range in self.replace_entry_ranges(start, close) {
                let as_ = self.top_level_as(range[0], range[1]);
                let alias = if as_ < 0 {
                    -1
                } else {
                    self.next_significant(as_ + 1, range[1])
                };
                if alias >= 0 {
                    target_aliases.insert(alias);
                }
            }
        }
        let mut out: Vec<Tok> = Vec::new();
        let mut i = start;
        while i < close {
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(") {
                let nested_end = self.nested_query_close(i, close)?;
                if nested_end >= 0 {
                    out.push(token);
                    let shadowed = self.nested_aliases(i + 1, nested_end)?;
                    let inner_sources = sources.without(&shadowed);
                    out.extend(self.qualify_replacement_names(
                        i + 1,
                        nested_end,
                        select,
                        &inner_sources,
                        true,
                        &IndexMap::new(),
                    )?);
                    out.push(self.tokens[nested_end as usize].clone());
                    i = nested_end + 1;
                    continue;
                }
            }
            if target_aliases.contains(&i)
                && let Some(renamed) = renamed_fields.get(&token.identifier_text().to_lowercase())
            {
                out.push(Token::raw(quote_ident(renamed)));
                i += 1;
                continue;
            }
            let previous = self.significant_before(i);
            let names_alias = previous >= 0 && self.tokens[previous as usize].is_keyword("AS");
            if !nested && is_name(&token) && !self.is_preceded_by_dot(i) && !names_alias {
                let name = token.identifier_text().to_string();
                let next = self.next_significant(i + 1, close);
                let call = next >= 0 && self.tokens[next as usize].is_punct("(");
                let dotted_call = next >= 0
                    && self.tokens[next as usize].is_punct(".")
                    && self.dotted_call_follows(i, close);
                if !call
                    && !dotted_call
                    && !self.in_syntax_role(i, close)
                    && !STRUCT_STAR_SYNTAX_WORDS.contains(&token.upper())
                {
                    if sources.aliases.contains(&name.to_lowercase()) {
                        out.push(token);
                        i += 1;
                        continue;
                    }
                    if let Some(reference) =
                        self.replacement_source_reference(select, &name, sources)?
                    {
                        let tail = self.path_tail(next, close);
                        out.push(Token::raw(format!("{reference}{}", tail.text)));
                        if tail.last_index >= 0 {
                            i = tail.last_index;
                        }
                        i += 1;
                        continue;
                    }
                }
            }
            out.push(token);
            i += 1;
        }
        Ok(out)
    }

    pub(crate) fn dotted_call_follows(&mut self, index: i32, end: i32) -> bool {
        let dot = self.next_significant(index + 1, end);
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
            return false;
        }
        let after = self.next_significant(field + 1, end);
        after >= 0 && self.tokens[after as usize].is_punct("(")
    }

    pub(crate) fn replacement_source_reference(
        &mut self,
        select: i32,
        name: &str,
        sources: &StructStarSources,
    ) -> Res<Option<String>> {
        let key = name.to_lowercase();
        if let Some(merged) = sources.using_sources.get(&key)
            && merged.len() > 1
        {
            let parts: Vec<String> = merged
                .iter()
                .map(|alias| format!("{}.{}", quote_ident(alias), quote_ident(name)))
                .collect();
            return Ok(Some(format!("COALESCE({})", parts.join(", "))));
        }
        let qualifier = self.replacement_source_qualifier(select, name, sources)?;
        Ok(qualifier.map(|qualifier| format!("{}.{}", quote_ident(&qualifier), quote_ident(name))))
    }

    pub(crate) fn replacement_source_qualifier(
        &mut self,
        select: i32,
        name: &str,
        sources: &StructStarSources,
    ) -> Res<Option<String>> {
        let owners = self.source_aliases_in(sources, name);
        if owners.len() == 1 {
            return Ok(Some(owners[0].clone()));
        }
        if owners.len() > 1 {
            if let Some(merged) = sources.using_sources.get(&name.to_lowercase()) {
                return Ok(Some(
                    merged.first().expect("NoSuchElementException").clone(),
                ));
            }
            return Err(invalid_query(format!("Column name {name} is ambiguous")));
        }
        let mut outer = self.parent_query_select(select)?;
        while outer >= 0 {
            let outer_owners = self.source_aliases_for(outer, name)?;
            if outer_owners.len() == 1 {
                return Ok(Some(outer_owners[0].clone()));
            }
            if outer_owners.len() > 1 {
                return Err(invalid_query(format!("Column name {name} is ambiguous")));
            }
            outer = self.parent_query_select(outer)?;
        }
        if self.enclosing_query_paren(select)? >= 0 {
            let statement_owners = self.statement_aliases_for(name)?;
            if statement_owners.len() == 1 {
                return Ok(Some(statement_owners[0].clone()));
            }
            if statement_owners.len() > 1 {
                return Err(invalid_query(format!("Column name {name} is ambiguous")));
            }
        }
        if sources.all_known {
            return Err(invalid_query(format!("Unrecognized name: {name}")));
        }
        Ok(None)
    }

    pub(crate) fn source_aliases_in(
        &mut self,
        sources: &StructStarSources,
        name: &str,
    ) -> Vec<String> {
        let key = name.to_lowercase();
        sources
            .columns_by_alias
            .iter()
            .filter(|(_, columns)| columns.contains(&key))
            .map(|(alias, _)| alias.clone())
            .collect()
    }

    pub(crate) fn struct_star_groups_by_position(
        &mut self,
        tail_start: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<bool> {
        for i in tail_start..end {
            if self.parenthesis_depth(i)? != query_depth
                || !self.tokens[i as usize].is_keyword("GROUP")
                || self.is_preceded_by_dot(i)
            {
                continue;
            }
            let by = self.next_significant(i + 1, end);
            if by < 0 || !self.tokens[by as usize].is_keyword("BY") {
                continue;
            }
            let mut clause_end = end;
            for k in (by + 1)..end {
                if self.parenthesis_depth(k)? == query_depth
                    && self.tokens[k as usize].kind == Kind::Ident
                    && !self.is_preceded_by_dot(k)
                    && STRUCT_STAR_CLAUSES.contains(self.tokens[k as usize].upper().as_str())
                {
                    clause_end = k;
                    break;
                }
            }
            if self.only(by + 1, clause_end).as_deref() == Some(ALL) {
                return Ok(true);
            }
            for range in self.top_level_ranges(by + 1, clause_end, query_depth)? {
                if self.is_column_position(range[0], range[1]) {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        Ok(false)
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn rewrite_aggregate_struct_star(
        &mut self,
        select: i32,
        end: i32,
        items: &[Vec<i32>],
        target_item: i32,
        target_star: i32,
        target_start: i32,
        target_dot: i32,
        except_open: i32,
        except_close: i32,
        replace_open: i32,
        tail_start: i32,
        query_depth: i32,
    ) -> Res<bool> {
        let mut operand = self.unwrapped_operand(target_start, target_dot)?;
        while operand[0] < operand[1] && self.tokens[operand[0] as usize].is_punct("(") {
            let close = self.matching_paren(operand[0])?;
            let inner = if close < 0 {
                -1
            } else {
                self.next_significant(operand[0] + 1, close)
            };
            let inner_end = if close < 0 {
                -1
            } else {
                self.previous_significant(close - 1)
            };
            if close < 0 || close >= operand[1] || inner < 0 || inner_end < inner {
                break;
            }
            operand = vec![inner, self.previous_significant(inner_end) + 1];
        }
        let call_open = self.next_significant(operand[0] + 1, operand[1]);
        let call_close = if call_open < 0 {
            -1
        } else {
            self.matching_paren(call_open)?
        };
        let group = self.group_by_all_keyword(tail_start, end, query_depth)?;
        if self.has_group_by(tail_start, end, query_depth)? && group < 0 {
            return Err(self.unsupported_struct_star_exclusion());
        }
        if replace_open >= 0
            || call_open < 0
            || !self.tokens[call_open as usize].is_punct("(")
            || call_close < 0
            || call_close >= operand[1]
        {
            return Err(self.unsupported_struct_star_exclusion());
        }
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
                return Err(self.unsupported_struct_star_exclusion());
            }
        }
        let mut group_end = end;
        for i in ((if group >= 0 { group } else { tail_start }) + 1)..end {
            if self.parenthesis_depth(i)? != query_depth
                || self.tokens[i as usize].kind != Kind::Ident
                || self.is_preceded_by_dot(i)
            {
                continue;
            }
            let name = self.tokens[i as usize].upper();
            if (group < 0 || name != "BY") && self.starts_struct_star_clause(i) && name != "WHERE" {
                group_end = i;
                break;
            }
        }
        let from_end = if group >= 0 { group } else { group_end };
        let mut order_start = -1;
        let mut limit_start = -1;
        for i in group_end..end {
            if self.parenthesis_depth(i)? != query_depth
                || self.tokens[i as usize].kind != Kind::Ident
                || self.is_preceded_by_dot(i)
            {
                continue;
            }
            let name = self.tokens[i as usize].upper();
            if name == "ORDER" && order_start < 0 {
                order_start = i;
            } else if (name == "LIMIT" || name == "OFFSET") && limit_start < 0 {
                limit_start = i;
            }
        }
        let mut having_start = -1;
        for i in group_end..end {
            if self.parenthesis_depth(i)? == query_depth
                && self.tokens[i as usize].is_keyword("HAVING")
                && !self.is_preceded_by_dot(i)
            {
                having_start = i;
                break;
            }
        }
        let mut having_end = end;
        if having_start >= 0 {
            for i in (having_start + 1)..end {
                if self.parenthesis_depth(i)? == query_depth
                    && self.tokens[i as usize].kind == Kind::Ident
                    && !self.is_preceded_by_dot(i)
                    && STRUCT_STAR_CLAUSES.contains(self.tokens[i as usize].upper().as_str())
                {
                    having_end = i;
                    break;
                }
            }
        }
        let having_outside =
            having_start >= 0 && !self.struct_star_aggregates(having_start + 1, having_end)?;

        let order_limit = if limit_start >= 0 { limit_start } else { end };
        let mut order_with_aggregate = false;
        if order_start >= 0 {
            let by = self.next_significant(order_start + 1, order_limit);
            let body_start = if by < 0 {
                -1
            } else {
                self.next_significant(by + 1, order_limit)
            };
            if body_start >= 0 {
                for range in self.top_level_ranges(body_start, order_limit, query_depth)? {
                    if self.struct_star_aggregates(range[0], range[1])? {
                        order_with_aggregate = true;
                        break;
                    }
                }
            }
        }
        let inner_clause_end = if order_with_aggregate {
            order_limit
        } else if order_start >= 0 {
            order_start
        } else {
            order_limit
        };
        let inner_tail_end = if having_outside {
            inner_clause_end.min(having_start)
        } else {
            inner_clause_end
        };

        let _sources = self.struct_star_sources(tail_start, end, query_depth)?;
        let mut output_names: Vec<Option<String>> = Vec::new();
        for (index, item) in items.iter().enumerate() {
            output_names.push(if index as i32 == target_item {
                None
            } else {
                self.output_name_text(item[0], item[1])
            });
        }
        let mut excluded: Vec<String> = Vec::new();
        if except_open >= 0 {
            for token in self.significant_2(except_open + 1, except_close) {
                if is_ident_like(&token) {
                    excluded.push(token.identifier_text().to_string());
                }
            }
        }
        let star_source = self.projection_source_for_star(target_star)?;
        for hidden in self.present_star_hidden_columns(target_star)? {
            if hidden != "_TABLE_SUFFIX"
                || star_source
                    .as_ref()
                    .is_some_and(|source| source.wildcard_table)
            {
                excluded.push(hidden);
            }
        }
        let excluded_names: IndexSet<String> =
            excluded.iter().map(|name| name.to_lowercase()).collect();
        self.reserve_struct_star_names(select, end);
        self.struct_star_taken_names
            .extend(excluded_names.iter().cloned());
        if let Some(aggregate_fields) = self.operand_fields(select, call_open + 1, call_close)? {
            self.struct_star_taken_names.extend(aggregate_fields);
        }
        for name in output_names.iter().flatten() {
            self.struct_star_taken_names.insert(name.to_lowercase());
        }
        let mut inner_names: Vec<Option<String>> = Vec::new();
        let mut renames: Vec<String> = Vec::new();
        let mut renamed_siblings: IndexMap<String, String> = IndexMap::new();
        let mut alias_number = 0;
        for (index, name) in output_names.iter().enumerate() {
            let Some(name) = name.as_ref().filter(|name| {
                index as i32 != target_item && excluded_names.contains(&name.to_lowercase())
            }) else {
                inner_names.push(name.clone());
                continue;
            };
            let mut temporary;
            loop {
                temporary = format!("_floci_projection_{alias_number}");
                alias_number += 1;
                if self
                    .struct_star_taken_names
                    .insert(temporary.to_lowercase())
                {
                    break;
                }
            }
            inner_names.push(Some(temporary.clone()));
            renames.push(format!(
                "{} AS {}",
                quote_ident(&temporary),
                quote_ident(name)
            ));
            renamed_siblings.insert(name.to_lowercase(), temporary);
        }

        let mut rewritten: Vec<Tok> = Vec::new();
        let star_alias = quote_ident(&self.struct_star_name("_floci_star"));
        rewritten.extend(lex("SELECT *")?);
        if !excluded.is_empty() {
            let distinct: IndexSet<&String> = excluded.iter().collect();
            rewritten.push(Token::raw(format!(
                " EXCLUDE ({})",
                quoted_list(distinct.into_iter())
            )));
        }
        if !renames.is_empty() {
            rewritten.push(Token::raw(format!(" RENAME ({})", renames.join(", "))));
        }
        rewritten.extend(lex(" FROM (SELECT")?);
        for index in 0..items.len() {
            rewritten.push(Token::raw(if index > 0 { ", " } else { " " }));
            if index as i32 == target_item {
                rewritten.push(Token::raw(format!("unnest({star_alias})")));
            } else {
                rewritten.push(Token::raw(quote_ident(
                    inner_names[index].as_deref().expect("NullPointerException"),
                )));
            }
        }
        rewritten.extend(lex(" FROM (SELECT")?);
        for (index, item) in items.iter().enumerate() {
            rewritten.push(Token::raw(if index > 0 { ", " } else { " " }));
            if index as i32 == target_item {
                rewritten.extend(slice(&self.tokens, target_start, target_dot));
                rewritten.push(Token::raw(format!(" AS {star_alias}")));
                continue;
            }
            let first = self.next_significant(item[0], item[1]);
            let inner_name = inner_names[index].clone().expect("NullPointerException");
            if output_names[index].as_deref() == Some(inner_name.as_str()) {
                rewritten.extend(without_trailing_space(&slice(&self.tokens, first, item[1])));
                continue;
            }
            let as_ = self.top_level_as(item[0], item[1]);
            let alias = if as_ >= 0 {
                as_
            } else {
                self.implicit_select_alias(item[0], item[1])
            };
            let expression_end = if alias >= 0 { alias } else { item[1] };
            rewritten.extend(without_trailing_space(&slice(
                &self.tokens,
                first,
                expression_end,
            )));
            rewritten.push(Token::raw(format!(" AS {}", quote_ident(&inner_name))));
        }
        rewritten.push(Token::raw(" "));
        rewritten.extend(without_trailing_space(&slice(
            &self.tokens,
            tail_start,
            from_end,
        )));
        let star_fields = self
            .operand_fields(select, call_open + 1, call_close)?
            .unwrap_or_default();
        let inner_reserved: IndexSet<String> = inner_names
            .iter()
            .flatten()
            .map(|name| name.to_lowercase())
            .collect();
        let inner_tail_first_end = if having_outside {
            having_start
        } else {
            inner_tail_end
        };
        if group_end < inner_tail_first_end {
            self.rewrite_renamed_output_references(
                group_end,
                inner_tail_first_end,
                &renamed_siblings,
            );
            rewritten.push(Token::raw(" "));
            let references = self.rewrite_star_field_references(
                group_end,
                inner_tail_first_end,
                &star_alias,
                &star_fields,
                &inner_reserved,
            )?;
            rewritten.extend(without_trailing_space(&references));
        }
        if having_outside && having_end < inner_clause_end {
            self.rewrite_renamed_output_references(having_end, inner_clause_end, &renamed_siblings);
            rewritten.push(Token::raw(" "));
            let references = self.rewrite_star_field_references(
                having_end,
                inner_clause_end,
                &star_alias,
                &star_fields,
                &inner_reserved,
            )?;
            rewritten.extend(without_leading_space(&without_trailing_space(&references)));
        }
        rewritten.extend(lex(") AS `_floci_group`) AS `_expanded`")?);
        if having_outside {
            rewritten.push(Token::raw(" WHERE "));
            rewritten.extend(without_leading_space(&without_trailing_space(&slice(
                &self.tokens,
                having_start + 1,
                having_end,
            ))));
        }
        if order_start >= 0 && !order_with_aggregate {
            rewritten.push(Token::raw(" "));
            rewritten.extend(without_trailing_space(&slice(
                &self.tokens,
                order_start,
                order_limit,
            )));
        }
        if limit_start >= 0 {
            rewritten.push(Token::raw(" "));
            rewritten.extend(slice(&self.tokens, limit_start, end));
        }
        self.tokens.splice(select as usize..end as usize, rewritten);
        Ok(true)
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn rewrite_replaced_order_paths(
        &mut self,
        group: i32,
        end: i32,
        target_start: i32,
        target_dot: i32,
        replace_open: i32,
        replace_close: i32,
        query_depth: i32,
    ) -> Res<i32> {
        let mut order_start = -1;
        for i in group..end {
            if self.parenthesis_depth(i)? == query_depth
                && self.tokens[i as usize].is_keyword("ORDER")
                && !self.is_preceded_by_dot(i)
            {
                order_start = i;
                break;
            }
        }
        if order_start < 0 {
            return Ok(end);
        }
        let by = self.next_significant(order_start + 1, end);
        let body_start = if by < 0 {
            -1
        } else {
            self.next_significant(by + 1, end)
        };
        if body_start < 0 {
            return Ok(end);
        }
        let mut body_end = end;
        for i in body_start..end {
            if self.parenthesis_depth(i)? == query_depth
                && !self.is_preceded_by_dot(i)
                && (self.tokens[i as usize].is_keyword("LIMIT")
                    || self.tokens[i as usize].is_keyword("OFFSET"))
            {
                body_end = i;
                break;
            }
        }
        let replaced_names = self.replace_targets(replace_open, replace_close);
        let ranges = self.top_level_ranges(body_start, body_end, query_depth)?;
        let mut dropped = 0;
        for range in ranges.iter().rev() {
            let removed = self.rewrite_replaced_grouped_order_item(
                range[0],
                range[1],
                target_start,
                target_dot,
                &replaced_names,
            );
            if removed > 0 {
                dropped += removed;
            }
        }
        Ok(end - dropped)
    }

    pub(crate) fn rewrite_replaced_grouped_order_item(
        &mut self,
        start: i32,
        end: i32,
        target_start: i32,
        target_dot: i32,
        replaced_names: &IndexSet<String>,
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
        if !replaced_names.contains(&name.to_lowercase()) {
            return -1;
        }
        self.tokens.drain(first as usize..field as usize);
        self.tokens[first as usize] = Token::raw(format!(
            "{}.{}",
            quote_ident("_expanded"),
            quote_ident(&name)
        ));
        field - first
    }

    pub(crate) fn has_group_by(
        &mut self,
        tail_start: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<bool> {
        for i in tail_start..end {
            if self.parenthesis_depth(i)? == query_depth
                && self.tokens[i as usize].is_keyword("GROUP")
                && !self.is_preceded_by_dot(i)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn group_by_all_keyword(
        &mut self,
        tail_start: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<i32> {
        for i in tail_start..end {
            if self.parenthesis_depth(i)? != query_depth
                || !self.tokens[i as usize].is_keyword("GROUP")
                || self.is_preceded_by_dot(i)
            {
                continue;
            }
            let by = self.next_significant(i + 1, end);
            if by < 0 || !self.tokens[by as usize].is_keyword("BY") {
                return Ok(-1);
            }
            let mut clause_end = end;
            for k in (by + 1)..end {
                if self.parenthesis_depth(k)? == query_depth
                    && self.tokens[k as usize].kind == Kind::Ident
                    && !self.is_preceded_by_dot(k)
                    && STRUCT_STAR_CLAUSES.contains(self.tokens[k as usize].upper().as_str())
                {
                    clause_end = k;
                    break;
                }
            }
            return Ok(if self.only(by + 1, clause_end).as_deref() == Some(ALL) {
                i
            } else {
                -1
            });
        }
        Ok(-1)
    }

    pub(crate) fn struct_star_qualify_start(
        &mut self,
        start: i32,
        end: i32,
        query_depth: i32,
    ) -> Res<i32> {
        for i in start..end {
            if self.parenthesis_depth(i)? == query_depth
                && self.tokens[i as usize].is_keyword("QUALIFY")
                && !self.is_preceded_by_dot(i)
            {
                return Ok(i);
            }
        }
        Ok(-1)
    }

    pub(crate) fn struct_star_grouping_positions(
        &mut self,
        items: &[Vec<i32>],
        target_item: i32,
        star_fields: Option<&IndexSet<String>>,
        excluded_fields: &IndexSet<String>,
    ) -> Res<Option<String>> {
        let Some(star_fields) = star_fields else {
            return Ok(None);
        };
        let star_fields_count = star_fields
            .iter()
            .filter(|field| !excluded_fields.contains(*field))
            .count() as i32;
        if star_fields_count == 0 {
            return Ok(None);
        }
        let mut positions: Vec<i32> = Vec::new();
        let mut position = 1;
        for (index, item) in items.iter().enumerate() {
            if index as i32 == target_item {
                for field in 0..star_fields_count {
                    positions.push(position + field);
                }
                position += star_fields_count;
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
            if !self.struct_star_aggregates(first, expression_end)?
                && !self.has_window_expression(item[0], expression_end)?
            {
                positions.push(position);
            }
            position += 1;
        }
        Ok(Some(
            positions
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        ))
    }

    #[expect(clippy::too_many_arguments)]
    pub(crate) fn rewrite_struct_star_by_grouping_positions(
        &mut self,
        select: i32,
        end: i32,
        items: &[Vec<i32>],
        target_item: i32,
        target_star: i32,
        target_start: i32,
        target_dot: i32,
        except_open: i32,
        except_close: i32,
        replace_open: i32,
        replace_close: i32,
        tail_start: i32,
        query_depth: i32,
    ) -> Res<bool> {
        let mut end = end;
        let mut group = -1;
        for i in tail_start..end {
            if self.parenthesis_depth(i)? == query_depth
                && self.tokens[i as usize].is_keyword("GROUP")
                && !self.is_preceded_by_dot(i)
            {
                group = i;
                break;
            }
        }
        if group < 0 {
            return Err(self.unsupported_struct_star_exclusion());
        }
        for i in tail_start..group {
            if self.parenthesis_depth(i)? == query_depth
                && self.tokens[i as usize].is_keyword("WINDOW")
                && !self.is_preceded_by_dot(i)
            {
                return Err(self.unsupported_struct_star_exclusion());
            }
        }
        if self.struct_star_aggregates(target_start, target_dot)? {
            return Err(self.unsupported_struct_star_exclusion());
        }
        let sources = self.struct_star_sources(tail_start, end, query_depth)?;
        let mut source_references: IndexMap<String, SourceReference> = IndexMap::new();
        let mut struct_projections: IndexMap<String, StructProjection> = IndexMap::new();
        end = self.rewrite_replaced_order_paths(
            group,
            end,
            target_start,
            target_dot,
            replace_open,
            replace_close,
            query_depth,
        )?;
        let mut alias_names: IndexSet<String> = IndexSet::new();
        let mut output_names: Vec<Option<String>> = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let name = if index as i32 == target_item {
                None
            } else {
                self.output_name_text(item[0], item[1])
            };
            if let Some(name) = &name {
                alias_names.insert(name.to_lowercase());
            }
            output_names.push(name);
        }
        let item_columns: Vec<ItemColumn> = Vec::new();
        self.reserve_struct_star_names(select, end);
        let star_fields = self.operand_fields(select, target_start, target_dot)?;
        if let Some(star_fields) = &star_fields {
            self.struct_star_taken_names
                .extend(star_fields.iter().cloned());
        }
        self.struct_star_taken_names
            .extend(alias_names.iter().cloned());
        let excluded_fields: IndexSet<String> = self
            .except_identifiers(except_open, except_close, true)
            .into_iter()
            .collect();
        let group_all = self.group_by_all_keyword(group, end, query_depth)?;
        let grouping_positions =
            if group_all < 0 || self.struct_star_qualify_start(group, end, query_depth)? < 0 {
                None
            } else {
                self.struct_star_grouping_positions(
                    items,
                    target_item,
                    star_fields.as_ref(),
                    &excluded_fields,
                )?
            };
        if let Some(grouping_positions) = grouping_positions {
            let by = self.next_significant(group_all + 1, end);
            let all = if by < 0 {
                -1
            } else {
                self.next_significant(by + 1, end)
            };
            if all >= 0 {
                self.tokens[all as usize] = Token::raw(grouping_positions);
            }
        }
        let mut expanded_star_fields: Vec<String> = Vec::new();
        if let Some(star_fields) = &star_fields {
            for field in star_fields {
                if !excluded_fields.contains(&field.to_lowercase()) {
                    expanded_star_fields.push(field.clone());
                }
            }
        }
        let reserved_output_names: IndexSet<String> = output_names
            .iter()
            .flatten()
            .map(|name| name.to_lowercase())
            .collect();
        let mut renamed_items: IndexMap<i32, String> = IndexMap::new();
        let mut renamed_star_fields: IndexMap<String, String> = IndexMap::new();
        let mut claimed_output_names: IndexSet<String> = IndexSet::new();
        let mut unavailable_output_names: IndexSet<String> = reserved_output_names.clone();
        for field in &expanded_star_fields {
            unavailable_output_names.insert(field.to_lowercase());
        }
        for (index, name) in output_names.iter().enumerate() {
            if index as i32 == target_item {
                for field in &expanded_star_fields {
                    if !claimed_output_names.insert(field.to_lowercase()) {
                        let renamed = suffixed_name(field, &mut unavailable_output_names);
                        claimed_output_names.insert(renamed.to_lowercase());
                        renamed_star_fields.insert(field.clone(), renamed);
                    }
                }
                continue;
            }
            if let Some(name) = name
                && !claimed_output_names.insert(name.to_lowercase())
            {
                let renamed = suffixed_name(name, &mut unavailable_output_names);
                claimed_output_names.insert(renamed.to_lowercase());
                renamed_items.insert(index as i32, renamed);
            }
        }
        let mut written_names: Vec<String> = Vec::new();
        let mut assigned_names: Vec<String> = Vec::new();
        let mut named_siblings = true;
        for (index, name) in output_names.iter().enumerate() {
            if index as i32 == target_item {
                for field in &expanded_star_fields {
                    written_names.push(field.clone());
                    assigned_names.push(renamed_star_fields.get(field).unwrap_or(field).clone());
                }
                continue;
            }
            let Some(name) = name else {
                named_siblings = false;
                break;
            };
            written_names.push(name.clone());
            assigned_names.push(renamed_items.get(&(index as i32)).unwrap_or(name).clone());
        }
        if named_siblings && assigned_names != written_names {
            self.validate_generated_order_by_names(
                select,
                tail_start,
                end,
                query_depth,
                &written_names,
                &assigned_names,
                Some(&sources),
            )?;
        }
        let mut substitutions = [0i32; 1];
        let mut rewritten_items: Vec<Option<Vec<Tok>>> = Vec::new();
        for (index, item) in items.iter().enumerate() {
            if index as i32 == target_item {
                rewritten_items.push(None);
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
            let before = substitutions[0];
            let expression = self.struct_star_flat_expression_11(
                first,
                expression_end,
                target_start,
                target_dot,
                &sources,
                &IndexSet::new(),
                &item_columns,
                false,
                &mut source_references,
                &mut struct_projections,
                &mut substitutions,
            )?;
            let mut rendered = without_trailing_space(&expression);
            if let Some(renamed) = renamed_items.get(&(index as i32)) {
                rendered.push(Token::raw(format!(" AS {}", quote_ident(renamed))));
            } else if as_ >= 0 {
                rendered.push(Token::raw(" "));
                rendered.extend(slice(&self.tokens, as_, item[1]));
            } else if substitutions[0] > before {
                if let Some(name) = self.output_name_text(item[0], item[1]) {
                    rendered.push(Token::raw(format!(" AS {}", quote_ident(&name))));
                }
            } else if expression_end < item[1] {
                rendered.push(Token::raw(" "));
                rendered.extend(slice(&self.tokens, expression_end, item[1]));
            }
            rewritten_items.push(Some(rendered));
        }
        let clauses = self.struct_star_flat_expression_11(
            group,
            end,
            target_start,
            target_dot,
            &sources,
            &alias_names,
            &item_columns,
            true,
            &mut source_references,
            &mut struct_projections,
            &mut substitutions,
        )?;
        let mut replacement: Vec<Tok> = Vec::new();
        if replace_open >= 0 {
            replacement = self.struct_star_replacement(
                replace_open,
                replace_close,
                target_start,
                target_dot,
                &sources,
                &item_columns,
                &mut source_references,
                &mut struct_projections,
            )?;
        }

        let mut excluded: Vec<String> = self.except_identifiers(except_open, except_close, false);
        let star_source = self.projection_source_for_star(target_star)?;
        for hidden in self.present_star_hidden_columns(target_star)? {
            if hidden != "_TABLE_SUFFIX"
                || star_source
                    .as_ref()
                    .is_some_and(|source| source.wildcard_table)
            {
                excluded.push(hidden);
            }
        }
        excluded.extend(generated_aliases(&source_references));
        for projection in struct_projections.values() {
            excluded.push(projection.alias.clone());
        }

        let mut rewritten: Vec<Tok> = Vec::new();
        rewritten.extend(lex("SELECT")?);
        let items_start = items.first().expect("NoSuchElementException")[0];
        rewritten.extend(slice(&self.tokens, select + 1, items_start));
        for index in 0..items.len() {
            rewritten.push(Token::raw(if index > 0 { ", " } else { " " }));
            if index as i32 != target_item {
                rewritten.extend(without_trailing_space(
                    rewritten_items[index]
                        .as_ref()
                        .expect("NullPointerException"),
                ));
                continue;
            }
            rewritten.push(Token::raw("*"));
            if !excluded.is_empty() {
                let distinct: IndexSet<&String> = excluded.iter().collect();
                rewritten.push(Token::raw(format!(
                    " EXCLUDE ({})",
                    quoted_list(distinct.into_iter())
                )));
            }
            if replace_open >= 0 {
                rewritten.push(Token::raw(" REPLACE ("));
                rewritten.extend(replacement.iter().cloned());
                rewritten.push(Token::raw(")"));
            }
            if !renamed_star_fields.is_empty() {
                rewritten.push(Token::raw(" RENAME ("));
                rewritten.push(Token::raw(
                    renamed_star_fields
                        .iter()
                        .map(|(key, value)| {
                            format!("{} AS {}", quote_ident(key), quote_ident(value))
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
                rewritten.push(Token::raw(")"));
            }
        }
        let query_operand = self.is_query_operand(target_start, target_dot)?;
        let operand_alias = quote_ident(&self.struct_star_name("_floci_operand"));
        if query_operand {
            rewritten.push(Token::raw(format!(" FROM (SELECT unnest({operand_alias})")));
            for reference in source_references.values() {
                rewritten.push(Token::raw(format!(", {}", quote_ident(&reference.alias))));
            }
            for projection in struct_projections.values() {
                rewritten.push(Token::raw(format!(", {}", quote_ident(&projection.alias))));
            }
            rewritten.extend(lex(" FROM (SELECT ")?);
            rewritten.extend(slice(&self.tokens, target_start, target_dot));
            rewritten.push(Token::raw(format!(" AS {operand_alias}")));
        } else {
            rewritten.extend(lex(" FROM (SELECT unnest(")?);
            rewritten.extend(slice(&self.tokens, target_start, target_dot));
            rewritten.extend(lex(")")?);
        }
        for reference in source_references.values() {
            rewritten.push(Token::raw(format!(
                ", {} AS {}",
                reference.path(),
                quote_ident(&reference.alias)
            )));
        }
        for projection in struct_projections.values() {
            rewritten.push(Token::raw(", "));
            rewritten.extend(projection.tokens.iter().cloned());
            rewritten.push(Token::raw(format!(
                " AS {}",
                quote_ident(&projection.alias)
            )));
        }
        rewritten.push(Token::raw(" "));
        rewritten.extend(without_trailing_space(&slice(
            &self.tokens,
            tail_start,
            group,
        )));
        rewritten.extend(lex(if query_operand {
            ") AS `_floci_operand_source`) AS `_expanded` "
        } else {
            ") AS `_expanded` "
        })?);
        rewritten.extend(clauses);
        self.tokens.splice(select as usize..end as usize, rewritten);
        Ok(true)
    }
}
