use super::*;
use crate::bq::meta::quote_ident;

#[derive(Debug, Clone)]
pub(crate) struct PartitionSpec {
    pub(crate) time_metadata: Option<IndexMap<String, Value>>,
    pub(crate) range_metadata: Option<IndexMap<String, Value>>,
    pub(crate) expression: PartitionExpression,
}

#[derive(Debug, Clone)]
pub(crate) struct Path {
    pub(crate) segments: Vec<String>,
    pub(crate) end: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OptionContext {
    CreateTable,
    Alter,
    Copy,
}

impl Statement {
    pub(crate) fn is_dml(&self) -> bool {
        matches!(
            self.kind,
            StatementKind::Insert
                | StatementKind::Update
                | StatementKind::Delete
                | StatementKind::Merge
        )
    }

    pub(crate) fn with_query_sql(&self, sql: &str) -> Statement {
        Statement {
            query_sql: Some(sql.to_string()),
            ..self.clone()
        }
    }
}

pub(crate) fn parse_statement_3(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
) -> Res<Statement> {
    parse_statement_4(sql, project_id, project_id, default_dataset_id)
}

pub(crate) fn parse_statement_4(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
) -> Res<Statement> {
    let parameters = QueryParameters::none();
    let mut translator = Translator::new(
        Some(project_id),
        Some(job_project_id),
        default_dataset_id,
        &parameters,
        IndexSet::new(),
    );
    translator.classify(sql)
}

pub(crate) fn parse_statement_4b(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
    temporary_tables: &[String],
) -> Res<Statement> {
    parse_statement_5(
        sql,
        project_id,
        project_id,
        default_dataset_id,
        temporary_tables,
    )
}

pub(crate) fn parse_statement_5(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    temporary_tables: &[String],
) -> Res<Statement> {
    let parameters = QueryParameters::none();
    let mut translator = Translator::new(
        Some(project_id),
        Some(job_project_id),
        default_dataset_id,
        &parameters,
        temporary_tables.iter().cloned().collect(),
    );
    translator.classify(sql)
}

pub(crate) fn translate_dml_4(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
) -> Res<Translation> {
    translate_dml_5(sql, project_id, default_dataset_id, parameters, &no_columns)
}

pub(crate) fn translate_dml_5(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
) -> Res<Translation> {
    translate_dml_6(
        sql,
        project_id,
        project_id,
        default_dataset_id,
        parameters,
        columns_of,
    )
}

pub(crate) fn translate_dml_6(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
) -> Res<Translation> {
    let mut translator = Translator::new(
        Some(project_id),
        Some(job_project_id),
        default_dataset_id,
        parameters,
        IndexSet::new(),
    );
    translator.columns_of = columns_of;
    translator.run_dml(sql)
}

pub(crate) static ARRAY_FUNCTIONS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    IndexSet::from([
        "ARRAY_AGG",
        "ARRAY_CONCAT",
        "ARRAY_CONCAT_AGG",
        "ARRAY_REVERSE",
        "ARRAY_SLICE",
        "SPLIT",
        "REGEXP_EXTRACT_ALL",
        "GENERATE_ARRAY",
        "GENERATE_DATE_ARRAY",
        "GENERATE_TIMESTAMP_ARRAY",
    ])
});

pub(crate) static ALTERABLE_OPTIONS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    IndexSet::from([
        "description",
        "friendly_name",
        "labels",
        "expiration_timestamp",
    ])
});

pub(crate) static BIGQUERY_TABLE_OPTIONS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    IndexSet::from([
        "partition_expiration_days",
        "require_partition_filter",
        "kms_key_name",
        "default_rounding_mode",
        "enable_change_history",
        "max_staleness",
        "enable_fine_grained_mutations",
        "storage_uri",
        "file_format",
        "table_format",
        "tags",
    ])
});

pub(crate) static UNSUPPORTED_TABLE_OPTIONS: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| {
        IndexSet::from([
            "partition_expiration_days",
            "require_partition_filter",
            "kms_key_name",
            "default_rounding_mode",
            "enable_change_history",
            "max_staleness",
            "enable_fine_grained_mutations",
            "storage_uri",
            "file_format",
            "table_format",
            "tags",
            "privacy_policy",
        ])
    });

pub(crate) const MERGE_UNNEST_SOURCE: &str = "_merge_source";

pub(crate) static IN_OPERAND_BOUNDARIES: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    IndexSet::from([
        "AND", "OR", "NOT", "WHEN", "THEN", "ELSE", "CASE", "SELECT", "WHERE", "ON", "HAVING",
        "QUALIFY", "BETWEEN", "IS",
    ])
});

pub(crate) static ALIAS_CLAUSES: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| IndexSet::from(["GROUP", "HAVING", "QUALIFY", "ORDER"]));

pub(crate) static FROM_CLAUSE_ENDS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    IndexSet::from([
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
    ])
});

pub(crate) static MERGE_CLAUSE_WORDS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    IndexSet::from([
        "MATCHED", "TARGET", "SOURCE", "INSERT", "VALUES", "ROW", "UPDATE", "DELETE",
    ])
});

pub(crate) static PARENLESS_FUNCTIONS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    IndexSet::from([
        "CURRENT_DATE",
        "CURRENT_DATETIME",
        "CURRENT_TIME",
        "CURRENT_TIMESTAMP",
    ])
});

pub(crate) static DATE_PART_ARGUMENT: LazyLock<IndexMap<&'static str, i32>> = LazyLock::new(|| {
    IndexMap::from([
        ("DATE_TRUNC", 1),
        ("DATETIME_TRUNC", 1),
        ("TIMESTAMP_TRUNC", 1),
        ("TIME_TRUNC", 1),
        ("LAST_DAY", 1),
        ("DATE_DIFF", 2),
        ("DATETIME_DIFF", 2),
        ("TIMESTAMP_DIFF", 2),
        ("TIME_DIFF", 2),
    ])
});

pub(crate) static DATE_PART_NAMES: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    IndexSet::from([
        "MICROSECOND",
        "MILLISECOND",
        "SECOND",
        "MINUTE",
        "HOUR",
        "DAY",
        "DAYOFWEEK",
        "DAYOFYEAR",
        "WEEK",
        "ISOWEEK",
        "MONTH",
        "QUARTER",
        "YEAR",
        "ISOYEAR",
        "DATE",
        "DATETIME",
        "TIME",
    ])
});

static RANGE_PARTITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?i-u:RANGE_BUCKET)\((`[^`]+`|[A-Za-z_][A-Za-z0-9_]*),(?i-u:GENERATE_ARRAY)\((-?[0-9]+),(-?[0-9]+)(?:,(-?[0-9]+))?\)\)$",
    )
    .expect("valid regex")
});

static TRUNC_PARTITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^((?i-u:TIMESTAMP|DATETIME|DATE))(?i-u:_TRUNC)\((`[^`]+`|[A-Za-z_][A-Za-z0-9_]*),((?i-u:HOUR|DAY|MONTH|YEAR))\)$",
    )
    .expect("valid regex")
});

static DATE_PARTITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i-u:DATE)\((`[^`]+`|[A-Za-z_][A-Za-z0-9_]*)\)$").expect("valid regex")
});

static IDENTIFIER_PARTITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:`[^`]+`|[A-Za-z_][A-Za-z0-9_]*)$").expect("valid regex"));

static DATE_ONLY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:-?[0-9]{4,}-[0-9]{2}-[0-9]{2})$").expect("valid regex"));

static DUCK_TIMESTAMP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(-?[0-9]{4,})-([0-9]{2})-([0-9]{2})[ T]([0-9]{2}):([0-9]{2}):([0-9]{2})(?:\.([0-9]+))?[ \t\n\x0B\f\r]*(Z|[+-][0-9]{2}(?::?[0-9]{2})?)?$",
    )
    .expect("valid regex")
});

static BIG_DECIMAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([+-]?)([0-9]*)(?:\.([0-9]*))?(?:[eE]([+-]?[0-9]+))?$").expect("valid regex")
});

fn map_of(entries: &[(&str, Value)]) -> IndexMap<String, Value> {
    entries
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

impl<'a> Translator<'a> {
    pub(crate) fn prepare(&mut self, sql: Option<&str>) -> Res<()> {
        let Some(sql) = sql.filter(|s| !jis_blank(s)) else {
            return Err(invalid_query("Syntax error: Unexpected end of script"));
        };
        self.tokens = Lexer::new(sql).tokenize()?;
        self.reject_braced_constructors()?;
        self.strip_trailing_semicolons();
        self.reject_scripts()?;
        self.validate_star_replacement_windows()?;
        self.quote_offset_identifiers();
        self.quote_keyword_field_names();
        self.parenthesize_interval_values();
        Ok(())
    }

    pub(crate) fn reject_braced_constructors(&mut self) -> Res<()> {
        if self.tokens.iter().any(|t| t.is_punct("{")) {
            return Err(invalid_query("Braced constructors are not supported"));
        }
        Ok(())
    }

    pub(crate) fn validate_star_replacement_windows(&mut self) -> Res<()> {
        let size = self.tokens.len() as i32;
        for star in 0..size {
            if !self.tokens[star as usize].is_punct("*") || !self.is_projection_star(star)? {
                continue;
            }
            let mut clause = self.next_significant(star + 1, size);
            if clause >= 0 && self.tokens[clause as usize].is_keyword("EXCEPT") {
                let open = self.next_significant(clause + 1, size);
                if open < 0 || !self.tokens[open as usize].is_punct("(") {
                    continue;
                }
                let close = self.matching_paren(open)?;
                clause = self.next_significant(close + 1, size);
            }
            if clause < 0 || !self.tokens[clause as usize].is_keyword("REPLACE") {
                continue;
            }
            let open = self.next_significant(clause + 1, size);
            if open < 0 || !self.tokens[open as usize].is_punct("(") {
                continue;
            }
            let close = self.matching_paren(open)?;
            let mut i = open;
            loop {
                i += 1;
                if i >= close {
                    break;
                }
                if self.tokens[i as usize].is_punct("(") {
                    let query_close = self.nested_query_close(i, close)?;
                    if query_close >= 0 {
                        i = query_close;
                        continue;
                    }
                }
                let previous = self.previous_significant_before(i);
                if self.tokens[i as usize].is_keyword("OVER")
                    && previous >= open
                    && self.tokens[previous as usize].is_punct(")")
                {
                    return Err(invalid_query(
                        "Cannot use analytic functions inside SELECT * REPLACE",
                    ));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn rewrite_array_subscripts(&mut self) -> Res<()> {
        let mut i: i32 = 0;
        while (i as usize) < self.tokens.len() {
            let t = self.tokens[i as usize].clone();
            let previous = self.previous_significant_before(i);
            if !t.is_punct("[")
                || previous < 0
                || !ends_array_operand(&self.tokens[previous as usize])
            {
                i += 1;
                continue;
            }
            let close = self.matching_array_subscript_bracket(i)?;
            let first = self.next_significant(i + 1, close);
            let mut accessor = if first >= 0 {
                self.tokens[first as usize].upper()
            } else {
                String::new()
            };
            let wrapped = matches!(
                accessor.as_str(),
                "OFFSET" | "SAFE_OFFSET" | "ORDINAL" | "SAFE_ORDINAL"
            ) && self.tokens[first as usize].kind == Kind::Ident;
            let start = self.array_operand_start(previous)?;
            if !wrapped && (first < 0 || !self.is_visibly_array(start, previous)?) {
                i += 1;
                continue;
            }
            let index: Vec<Tok>;
            if wrapped {
                let open = self.next_significant(first + 1, close);
                if open < 0 || !self.tokens[open as usize].is_punct("(") || {
                    let open_close = self.matching_paren(open)?;
                    self.next_significant(open_close + 1, close) >= 0
                } {
                    return Err(invalid_query(format!(
                        "Syntax error: Expected \")\" after {accessor} in an array subscript"
                    )));
                }
                let open_close = self.matching_paren(open)?;
                index = self.tokens[(open + 1) as usize..open_close as usize].to_vec();
            } else {
                accessor = "OFFSET".to_string();
                index = self.tokens[(i + 1) as usize..close as usize].to_vec();
            }
            let ordinal_base = if accessor.ends_with("ORDINAL") { 1 } else { 0 };
            let array: Vec<Tok> = self.tokens[start as usize..i as usize].to_vec();
            let bound = if ordinal_base == 0 { "" } else { " + 1" };
            let position = if ordinal_base == 0 {
                "_s.i + 1"
            } else {
                "_s.i"
            };
            let body = if accessor.starts_with("SAFE_") {
                format!(
                    "CASE WHEN _s.i >= {ordinal_base} AND _s.i < len(_s.a){bound} THEN _s.a[{position}] END"
                )
            } else {
                format!(
                    "CASE WHEN _s.i IS NULL OR _s.a IS NULL THEN NULL WHEN _s.i < {ordinal_base} THEN error('Array index ' || CAST(_s.i AS VARCHAR) || ' is out of bounds (underflow)') WHEN _s.i >= len(_s.a){bound} THEN error('Array index ' || CAST(_s.i AS VARCHAR) || ' is out of bounds (overflow)') ELSE _s.a[{position}] END"
                )
            };
            let mut replacement: Vec<Tok> = vec![
                Token::new(Kind::Punct, "(", Some("(".to_string())),
                Token::raw(INDEXED_AGGREGATE_PREFIX),
            ];
            replacement.extend(array);
            replacement.push(Token::raw(", i := "));
            replacement.extend(index);
            replacement.push(Token::raw(format!(")], lambda _s: {body})[1]")));
            replacement.push(Token::new(Kind::Punct, ")", Some(")".to_string())));
            self.tokens
                .splice(start as usize..=close as usize, replacement);
            i = start;
        }
        Ok(())
    }

    pub(crate) fn is_visibly_array(&mut self, start: i32, last: i32) -> Res<bool> {
        let first = self.tokens[start as usize].clone();
        if first.is_punct("(")
            && self.tokens[last as usize].is_punct(")")
            && self.matching_paren(start)? == last
        {
            let inner_start = self.next_significant(start + 1, last);
            let inner_last = self.previous_significant_before(last);
            return Ok(inner_start >= 0
                && inner_last >= inner_start
                && self.is_visibly_array(inner_start, inner_last)?);
        }
        if first.is_punct("[") || first.is_keyword("ARRAY") || self.is_array_cast(start, last)? {
            return Ok(true);
        }
        if first.kind != Kind::Ident
            || !ARRAY_FUNCTIONS.contains(first.upper().as_str())
            || !self.tokens[last as usize].is_punct(")")
        {
            return Ok(false);
        }
        let open = self.next_significant(start + 1, last + 1);
        if open < 0 || !self.tokens[open as usize].is_punct("(") {
            return Ok(false);
        }
        let close = self.matching_paren(open)?;
        if close == last {
            return Ok(true);
        }
        let over = self.next_significant(close + 1, last + 1);
        let window = if over >= 0 && self.tokens[over as usize].is_keyword("OVER") {
            self.next_significant(over + 1, last + 1)
        } else {
            -1
        };
        Ok(window >= 0
            && self.tokens[window as usize].is_punct("(")
            && self.matching_paren(window)? == last)
    }

    pub(crate) fn is_array_cast(&mut self, start: i32, last: i32) -> Res<bool> {
        let first = self.tokens[start as usize].clone();
        if !(first.is_keyword("CAST") || first.is_keyword("SAFE_CAST"))
            || !self.tokens[last as usize].is_punct(")")
        {
            return Ok(false);
        }
        let open = self.next_significant(start + 1, last + 1);
        if open < 0
            || !self.tokens[open as usize].is_punct("(")
            || self.matching_paren(open)? != last
        {
            return Ok(false);
        }
        let type_index = self.previous_significant_before(last);
        if type_index >= 0 && self.tokens[type_index as usize].kind == Kind::Raw {
            let text = jtrim(&self.tokens[type_index as usize].text);
            return Ok(text.starts_with("AS ") && text.ends_with("[]"));
        }
        let mut nesting = 0;
        for i in open + 1..last {
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(") || token.is_punct("[") || token.is_punct("{") {
                nesting += 1;
            } else if token.is_punct(")") || token.is_punct("]") || token.is_punct("}") {
                nesting -= 1;
            } else if nesting == 0 && token.is_keyword("AS") {
                let target = self.next_significant(i + 1, last);
                return Ok(target >= 0 && self.tokens[target as usize].is_keyword("ARRAY"));
            }
        }
        Ok(false)
    }

    pub(crate) fn array_operand_start(&mut self, last: i32) -> Res<i32> {
        let t = self.tokens[last as usize].clone();
        let mut start;
        if t.is_punct(")") {
            start = self.matching_open(last, "(", ")")?;
            let name = self.previous_significant_before(start);
            if name >= 0 && self.tokens[name as usize].is_keyword("OVER") {
                let call = self.previous_significant_before(name);
                return if call >= 0 && self.tokens[call as usize].is_punct(")") {
                    self.array_operand_start(call)
                } else {
                    Ok(start)
                };
            }
            if name >= 0 && self.tokens[name as usize].kind == Kind::Ident && {
                let n = &self.tokens[name as usize];
                ends_array_operand(n)
                    || matches!(n.upper().as_str(), "IF" | "CAST" | "EXTRACT" | "ARRAY")
            } {
                start = name;
            }
        } else if t.is_punct("]") {
            start = self.matching_open(last, "[", "]")?;
            let before = self.previous_significant_before(start);
            if before >= 0 && self.tokens[before as usize].is_keyword("ARRAY") {
                return Ok(before);
            }
            if before >= 0 && ends_array_operand(&self.tokens[before as usize]) {
                return self.array_operand_start(before);
            }
            return Ok(start);
        } else {
            start = last;
            let over = self.previous_significant_before(last);
            if over >= 0 && self.tokens[over as usize].is_keyword("OVER") {
                let call = self.previous_significant_before(over);
                return if call >= 0 && self.tokens[call as usize].is_punct(")") {
                    self.array_operand_start(call)
                } else {
                    Ok(start)
                };
            }
        }
        let mut dot = self.previous_significant_before(start);
        while dot >= 0 && self.tokens[dot as usize].is_punct(".") {
            let name = self.previous_significant_before(dot);
            if name >= 0
                && (self.tokens[name as usize].is_punct(")")
                    || self.tokens[name as usize].is_punct("]"))
            {
                return self.array_operand_start(name);
            }
            if name < 0 || !matches!(self.tokens[name as usize].kind, Kind::Ident | Kind::Qident) {
                break;
            }
            start = name;
            dot = self.previous_significant_before(start);
        }
        Ok(start)
    }

    pub(crate) fn previous_significant_before(&mut self, before: i32) -> i32 {
        let mut k = before - 1;
        while k >= 0 && self.tokens[k as usize].kind == Kind::Space {
            k -= 1;
        }
        k
    }

    pub(crate) fn matching_array_subscript_bracket(&mut self, open: i32) -> Res<i32> {
        let mut depth = 0;
        for k in open..self.tokens.len() as i32 {
            if self.tokens[k as usize].is_punct("[") {
                depth += 1;
            } else if self.tokens[k as usize].is_punct("]") {
                depth -= 1;
                if depth == 0 {
                    return Ok(k);
                }
            }
        }
        Err(invalid_query("Syntax error: Unclosed \"[\""))
    }

    pub(crate) fn matching_open(
        &mut self,
        close: i32,
        open_text: &str,
        close_text: &str,
    ) -> Res<i32> {
        let mut depth = 0;
        let mut k = close;
        while k >= 0 {
            if self.tokens[k as usize].is_punct(close_text) {
                depth += 1;
            } else if self.tokens[k as usize].is_punct(open_text) {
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

    pub(crate) fn starts_cte(&mut self, after_name: i32) -> bool {
        if after_name < 0 || !self.tokens[after_name as usize].is_keyword("AS") {
            return false;
        }
        let open = self.next_significant(after_name + 1, self.tokens.len() as i32);
        open >= 0 && self.tokens[open as usize].is_punct("(")
    }

    pub(crate) fn quote_keyword_field_names(&mut self) {
        for i in 0..self.tokens.len() as i32 {
            let t = self.tokens[i as usize].clone();
            let dot = if t.kind == Kind::Ident {
                self.significant_before(i)
            } else {
                -1
            };
            if dot >= 0
                && self.tokens[dot as usize].is_punct(".")
                && (CLAUSE_END_KEYWORDS.contains(t.upper().as_str()) || t.is_keyword("FROM"))
            {
                self.tokens[i as usize] =
                    Token::new(Kind::Qident, format!("`{}`", t.text), Some(t.text.clone()));
            }
        }
    }

    pub(crate) fn quote_offset_identifiers(&mut self) {
        let mut limit_seen_outer: Vec<bool> = Vec::new();
        let mut limit_seen = false;
        let mut previous: Option<Tok> = None;
        for i in 0..self.tokens.len() as i32 {
            let t = self.tokens[i as usize].clone();
            if t.kind == Kind::Space {
                continue;
            }
            if t.is_punct("(") || t.is_punct("[") {
                limit_seen_outer.push(limit_seen);
                limit_seen = false;
            } else if t.is_punct(")") || t.is_punct("]") {
                limit_seen = limit_seen_outer.pop().unwrap_or(false);
            } else if t.is_keyword("SELECT") {
                limit_seen = false;
            } else if t.is_keyword("LIMIT") {
                limit_seen = true;
            } else if t.is_keyword("OFFSET") {
                let next = self.next_significant(i + 1, self.tokens.len() as i32);
                let keyword = limit_seen
                    || (previous.as_ref().is_some_and(|p| p.is_keyword("WITH"))
                        && !self.starts_cte(next))
                    || (next >= 0 && self.tokens[next as usize].is_punct("("));
                if !keyword {
                    self.tokens[i as usize] =
                        Token::new(Kind::Qident, format!("`{}`", t.text), Some(t.text.clone()));
                }
            }
            previous = Some(t);
        }
    }

    pub(crate) fn parenthesize_interval_values(&mut self) {
        let sig = self.significant_indexes();
        let sig_tokens: Vec<Tok> = sig
            .iter()
            .map(|&index| self.tokens[index as usize].clone())
            .collect();
        let mut inserts: Vec<(i32, i32)> = Vec::new();
        for k in 0..sig_tokens.len() as i32 {
            if !sig_tokens[k as usize].is_keyword("INTERVAL") {
                continue;
            }
            let end = interval_end(&sig_tokens, k);
            if end < 0 {
                continue;
            }
            let part = if sig_tokens[(end - 1) as usize].is_keyword("TO") {
                end - 2
            } else {
                end
            };
            let first = k + 1;
            let last = part - 1;
            let value = &sig_tokens[first as usize];
            let literal =
                first == last && (value.kind == Kind::Number || value.kind == Kind::String);
            let grouped = value.is_punct("(") && closing_paren(&sig_tokens, first) == last;
            if literal || grouped {
                continue;
            }
            inserts.push((sig[first as usize], 0));
            inserts.push((sig[last as usize] + 1, 1));
        }
        inserts.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (at, side) in inserts {
            let paren = if side == 0 { "(" } else { ")" };
            self.tokens.insert(
                at as usize,
                Token::new(Kind::Punct, paren, Some(paren.to_string())),
            );
        }
    }

    pub(crate) fn classify(&mut self, sql: &str) -> Res<Statement> {
        self.prepare(Some(sql))?;
        let sig = self.significant_indexes();
        if sig.is_empty() {
            return Err(invalid_query("Syntax error: Unexpected end of script"));
        }
        let first_token = self.tokens[sig[0] as usize].clone();
        let first = first_token.upper();
        if first == "SELECT" || first == "WITH" || first_token.is_punct("(") {
            return Ok(self.statement(StatementKind::Query, "SELECT", None));
        }
        match first.as_str() {
            "INSERT" | "UPDATE" | "DELETE" | "MERGE" => {
                let mut at = 1;
                if at < sig.len() as i32
                    && ((first == "INSERT" || first == "MERGE")
                        && self.keyword_at(&sig, at, "INTO")
                        || first == "DELETE" && self.keyword_at(&sig, at, "FROM"))
                {
                    at += 1;
                }
                let segments = self.path_at(&sig, at)?.segments;
                let target = self.resolve_table_1(&segments)?;
                if (first == "UPDATE" || first == "DELETE") && !self.has_top_level_keyword("WHERE")
                {
                    return Err(invalid_query(format!("{first} must have a WHERE clause")));
                }
                let kind = match first.as_str() {
                    "INSERT" => StatementKind::Insert,
                    "UPDATE" => StatementKind::Update,
                    "DELETE" => StatementKind::Delete,
                    _ => StatementKind::Merge,
                };
                Ok(self.statement(kind, &first, target))
            }
            "TRUNCATE" => {
                self.expect_keyword(&sig, 1, "TABLE")?;
                let segments = self.path_at(&sig, 2)?.segments;
                let target = self.resolve_table_1(&segments)?;
                Ok(self.statement(StatementKind::Truncate, "TRUNCATE_TABLE", target))
            }
            "CREATE" => self.classify_create(&sig),
            "DROP" => self.classify_drop(&sig),
            "ALTER" => self.classify_alter(&sig),
            _ => Err(invalid_query(format!(
                "Statement type {first} is not supported by the floci BigQuery emulator yet."
            ))),
        }
    }

    pub(crate) fn classify_create(&mut self, sig: &[i32]) -> Res<Statement> {
        let mut at = 1;
        let mut or_replace = false;
        if self.keyword_at(sig, at, "OR") {
            self.expect_keyword(sig, at + 1, "REPLACE")?;
            or_replace = true;
            at += 2;
        }
        if self.keyword_at(sig, at, "TEMP") || self.keyword_at(sig, at, "TEMPORARY") {
            return Err(invalid_query(
                "Temporary tables need a multi-statement script, which the floci BigQuery emulator does not support.",
            ));
        }
        let mut materialized = false;
        if self.keyword_at(sig, at, "MATERIALIZED") {
            materialized = true;
            at += 1;
        }
        let mut object = if at < sig.len() as i32 {
            self.tokens[sig[at as usize] as usize].upper()
        } else {
            String::new()
        };
        at += 1;
        if object == "TABLE" && self.keyword_at(sig, at, "FUNCTION") {
            object = "TABLE FUNCTION".to_string();
            at += 1;
        }
        let mut if_not_exists = false;
        if self.keyword_at(sig, at, "IF") {
            self.expect_keyword(sig, at + 1, "NOT")?;
            self.expect_keyword(sig, at + 2, "EXISTS")?;
            if_not_exists = true;
            at += 3;
        }
        if or_replace && if_not_exists {
            return Err(invalid_query(
                "CREATE statements cannot combine OR REPLACE and IF NOT EXISTS",
            ));
        }
        let path = self.path_at(sig, at)?;
        match object.as_str() {
            "SCHEMA" => {
                let dataset = self.dataset_of(&path.segments)?;
                Ok(Statement::new(
                    StatementKind::CreateSchema,
                    "CREATE_SCHEMA",
                    None,
                    Some(dataset),
                    or_replace,
                    if_not_exists,
                    false,
                    false,
                    false,
                    None,
                    None,
                ))
            }
            "TABLE" => {
                let target = self.resolve_table_1(&path.segments)?;
                let size = self.tokens.len() as i32;
                let copy = self.next_significant(path.end, size);
                if copy >= 0 && self.tokens[copy as usize].is_keyword("COPY") {
                    let source_at =
                        sig.iter().position(|&s| s == copy).map_or(-1, |p| p as i32) + 1;
                    let source = self.path_at(sig, source_at)?;
                    let after_source = self.next_significant(source.end, size);
                    let mut options = None;
                    if after_source >= 0 {
                        if !self.tokens[after_source as usize].is_keyword("OPTIONS") {
                            return Err(invalid_query(
                                "Syntax error: Unexpected tokens after COPY source table.",
                            ));
                        }
                        options = Some(self.table_options_2(after_source, OptionContext::Copy)?);
                    }
                    let copy_source = self.resolve_table_1(&source.segments)?;
                    return Ok(Statement {
                        options,
                        copy_source,
                        ..Statement::new(
                            StatementKind::CreateTable,
                            "CREATE_TABLE_COPY",
                            target,
                            None,
                            or_replace,
                            if_not_exists,
                            false,
                            false,
                            false,
                            None,
                            None,
                        )
                    });
                }
                let as_index = self.top_level_as_select(path.end);
                if as_index >= 0 {
                    let partitioning = self.create_table_partitioning(path.end, as_index)?;
                    if partitioning
                        .as_ref()
                        .and_then(|p| p.time_metadata.as_ref())
                        .is_some_and(|m| !m.contains_key("field"))
                    {
                        return Err(invalid_query(
                            "CREATE TABLE AS SELECT does not support ingestion-time partitioning",
                        ));
                    }
                    let clustering_fields = self.create_table_clustering(path.end, as_index)?;
                    let options = self.top_level_keyword(path.end, as_index, "OPTIONS");
                    let table_options = if options >= 0 {
                        Some(self.table_options_3(options, OptionContext::CreateTable, as_index)?)
                    } else {
                        None
                    };
                    let query_sql = self.text_2(as_index + 1, self.tokens.len() as i32);
                    let query_first_parameter = self.positional_parameters_before(as_index);
                    return Ok(Statement {
                        options: table_options,
                        time_partitioning: partitioning
                            .as_ref()
                            .and_then(|p| p.time_metadata.clone()),
                        range_partitioning: partitioning
                            .as_ref()
                            .and_then(|p| p.range_metadata.clone()),
                        partition_expression: partitioning.as_ref().map(|p| p.expression),
                        clustering_fields,
                        query_first_parameter,
                        ..Statement::new(
                            StatementKind::CreateTable,
                            "CREATE_TABLE_AS_SELECT",
                            target,
                            None,
                            or_replace,
                            if_not_exists,
                            false,
                            false,
                            false,
                            Some(query_sql),
                            None,
                        )
                    });
                }
                let open = self.next_significant(path.end, size);
                if open < 0 || !self.tokens[open as usize].is_punct("(") {
                    return Err(invalid_query(
                        "CREATE TABLE needs a column list, AS SELECT, or COPY source_table",
                    ));
                }
                let close = self.matching_paren(open)?;
                let columns = self.column_definitions(open, close)?;
                let suffix_start = close + 1;
                let size = self.tokens.len() as i32;
                let partitioning = self.create_table_partitioning(suffix_start, size)?;
                let clustering_fields = self.create_table_clustering(suffix_start, size)?;
                let options = self.top_level_keyword(suffix_start, size, "OPTIONS");
                let table_options = if options >= 0 {
                    Some(self.table_options_2(options, OptionContext::CreateTable)?)
                } else {
                    None
                };
                Ok(Statement {
                    options: table_options,
                    time_partitioning: partitioning.as_ref().and_then(|p| p.time_metadata.clone()),
                    range_partitioning: partitioning
                        .as_ref()
                        .and_then(|p| p.range_metadata.clone()),
                    partition_expression: partitioning.as_ref().map(|p| p.expression),
                    clustering_fields,
                    ..Statement::new(
                        StatementKind::CreateTable,
                        "CREATE_TABLE",
                        target,
                        None,
                        or_replace,
                        if_not_exists,
                        false,
                        false,
                        false,
                        None,
                        Some(columns),
                    )
                })
            }
            "TABLE FUNCTION" => self.create_table_function(&path, or_replace, if_not_exists),
            "VIEW" => {
                let target = self.resolve_table_1(&path.segments)?;
                let as_index = self.top_level_as_select(path.end);
                if as_index < 0 {
                    return Err(invalid_query("CREATE VIEW needs AS followed by a query"));
                }
                let query_sql =
                    jtrim(&self.text_2(as_index + 1, self.tokens.len() as i32)).to_string();
                Ok(Statement::new(
                    StatementKind::CreateView,
                    if materialized {
                        "CREATE_MATERIALIZED_VIEW"
                    } else {
                        "CREATE_VIEW"
                    },
                    target,
                    None,
                    or_replace,
                    if_not_exists,
                    false,
                    false,
                    materialized,
                    Some(query_sql),
                    None,
                ))
            }
            _ => Err(invalid_query(format!(
                "CREATE {object} is not supported by the floci BigQuery emulator yet."
            ))),
        }
    }

    pub(crate) fn create_table_function(
        &mut self,
        path: &Path,
        or_replace: bool,
        if_not_exists: bool,
    ) -> Res<Statement> {
        let target = self.resolve_table_1(&path.segments)?;
        let open = self.next_significant(path.end, self.tokens.len() as i32);
        if open < 0 || !self.tokens[open as usize].is_punct("(") {
            return Err(invalid_query(
                "CREATE TABLE FUNCTION requires a parameter list",
            ));
        }
        let close = self.matching_paren(open)?;
        let mut parameters: Vec<TableFieldSchema> = Vec::new();
        for argument in split_arguments(&self.tokens, open + 1, close) {
            let parts: Vec<Tok> = argument
                .into_iter()
                .filter(|t| t.kind != Kind::Space)
                .collect();
            if parts.is_empty() {
                continue;
            }
            if parts.len() < 2 || parts[0].kind != Kind::Ident && parts[0].kind != Kind::Qident {
                return Err(invalid_query(format!(
                    "CREATE TABLE FUNCTION parameter {} requires a name and a type",
                    parameters.len() + 1
                )));
            }
            parameters.push(TableFieldSchema {
                name: Some(parts[0].identifier_text().to_string()),
                type_: Some(
                    parts[1..]
                        .iter()
                        .map(|t| t.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_uppercase(),
                ),
                ..TableFieldSchema::default()
            });
        }
        let as_index = self.top_level_as_select(close + 1);
        if as_index < 0 {
            return Err(invalid_query(
                "CREATE TABLE FUNCTION needs AS followed by a query",
            ));
        }
        let size = self.tokens.len() as i32;
        let body_open = self.next_significant(as_index + 1, size);
        let mut body = jtrim(&self.text_2(as_index + 1, size)).to_string();
        if self.tokens[body_open as usize].is_punct("(") {
            let body_close = self.matching_paren(body_open)?;
            if self.next_significant(body_close + 1, size) < 0 {
                body = jtrim(&self.text_2(body_open + 1, body_close)).to_string();
            }
        }
        Ok(Statement::new(
            StatementKind::CreateTableFunction,
            "CREATE_TABLE_FUNCTION",
            target,
            None,
            or_replace,
            if_not_exists,
            false,
            false,
            false,
            Some(body),
            Some(parameters),
        ))
    }

    pub(crate) fn classify_drop(&mut self, sig: &[i32]) -> Res<Statement> {
        let mut at = 1;
        let mut materialized = false;
        if self.keyword_at(sig, at, "MATERIALIZED") {
            materialized = true;
            at += 1;
        }
        let object = if at < sig.len() as i32 {
            self.tokens[sig[at as usize] as usize].upper()
        } else {
            String::new()
        };
        at += 1;
        let mut if_exists = false;
        if self.keyword_at(sig, at, "IF") {
            self.expect_keyword(sig, at + 1, "EXISTS")?;
            if_exists = true;
            at += 2;
        }
        let path = self.path_at(sig, at)?;
        let size = self.tokens.len() as i32;
        let after = self.next_significant(path.end, size);
        let schema = object == "SCHEMA";
        let cascade = schema && after >= 0 && self.tokens[after as usize].is_keyword("CASCADE");
        let trailing = if cascade
            || (schema && after >= 0 && self.tokens[after as usize].is_keyword("RESTRICT"))
        {
            self.next_significant(after + 1, size)
        } else {
            after
        };
        if trailing >= 0 {
            return Err(invalid_query(format!(
                "Syntax error: Unexpected \"{}\"",
                self.tokens[trailing as usize].text
            )));
        }
        match object.as_str() {
            "SCHEMA" => {
                let dataset = self.dataset_of(&path.segments)?;
                Ok(Statement::new(
                    StatementKind::DropSchema,
                    "DROP_SCHEMA",
                    None,
                    Some(dataset),
                    false,
                    false,
                    if_exists,
                    cascade,
                    false,
                    None,
                    None,
                ))
            }
            "TABLE" => {
                let target = self.resolve_table_1(&path.segments)?;
                Ok(Statement::new(
                    StatementKind::DropTable,
                    "DROP_TABLE",
                    target,
                    None,
                    false,
                    false,
                    if_exists,
                    false,
                    false,
                    None,
                    None,
                ))
            }
            "VIEW" => {
                let target = self.resolve_table_1(&path.segments)?;
                Ok(Statement::new(
                    StatementKind::DropView,
                    if materialized {
                        "DROP_MATERIALIZED_VIEW"
                    } else {
                        "DROP_VIEW"
                    },
                    target,
                    None,
                    false,
                    false,
                    if_exists,
                    false,
                    materialized,
                    None,
                    None,
                ))
            }
            _ => Err(invalid_query(format!(
                "DROP {object} is not supported by the floci BigQuery emulator yet."
            ))),
        }
    }

    pub(crate) fn classify_alter(&mut self, sig: &[i32]) -> Res<Statement> {
        let object = if sig.len() > 1 {
            self.tokens[sig[1] as usize].upper()
        } else {
            String::new()
        };
        if object != "TABLE" && object != "VIEW" {
            return Err(invalid_query(format!(
                "ALTER {object} is not supported by the floci BigQuery emulator yet."
            )));
        }
        let mut at = 2;
        let mut if_exists = false;
        if self.keyword_at(sig, at, "IF") {
            self.expect_keyword(sig, at + 1, "EXISTS")?;
            if_exists = true;
            at += 2;
        }
        let path = self.path_at(sig, at)?;
        let target = self.resolve_table_1(&path.segments)?;
        let size = self.tokens.len() as i32;
        let set = self.next_significant(path.end, size);
        let options = if set < 0 {
            -1
        } else {
            self.next_significant(set + 1, size)
        };
        if set < 0
            || !self.tokens[set as usize].is_keyword("SET")
            || options < 0
            || !self.tokens[options as usize].is_keyword("OPTIONS")
        {
            return Err(invalid_query(format!(
                "ALTER {object} is only supported with SET OPTIONS by the floci BigQuery emulator yet."
            )));
        }
        let kind = if object == "TABLE" {
            StatementKind::AlterTable
        } else {
            StatementKind::AlterView
        };
        let values = self.table_options_2(options, OptionContext::Alter)?;
        Ok(Statement {
            options: Some(values),
            ..Statement::new(
                kind,
                format!("ALTER_{object}"),
                target,
                None,
                false,
                false,
                if_exists,
                false,
                false,
                None,
                None,
            )
        })
    }

    pub(crate) fn table_options_2(
        &mut self,
        options: i32,
        context: OptionContext,
    ) -> Res<IndexMap<String, Value>> {
        let end = self.tokens.len() as i32;
        self.table_options_3(options, context, end)
    }

    pub(crate) fn table_options_3(
        &mut self,
        options: i32,
        context: OptionContext,
        end: i32,
    ) -> Res<IndexMap<String, Value>> {
        let open = self.next_significant(options + 1, end);
        if open < 0 || !self.tokens[open as usize].is_punct("(") {
            return Err(invalid_query("Syntax error: Expected \"(\" after OPTIONS"));
        }
        let close = self.matching_paren(open)?;
        let trailing = self.next_significant(close + 1, end);
        if trailing >= 0 {
            return Err(invalid_query(format!(
                "Syntax error: Unexpected \"{}\"",
                self.tokens[trailing as usize].text
            )));
        }
        let mut values: IndexMap<String, Value> = IndexMap::new();
        let mut option_names: Vec<String> = Vec::new();
        let mut depth = 0;
        let mut start = open + 1;
        let mut positional_before = 0;
        for k in open + 1..=close {
            let t = self.tokens[k as usize].clone();
            if k == close || (depth == 0 && t.is_punct(",")) {
                let item = self.significant_2(start, k);
                if !item.is_empty() {
                    read_option(&item, &mut values, positional_before, context)?;
                    option_names.push(item[0].text.to_lowercase());
                    positional_before += item
                        .iter()
                        .filter(|token| token.kind == Kind::PositionalParam)
                        .count() as i32;
                }
                start = k + 1;
            } else if t.is_punct("(") || t.is_punct("[") {
                depth += 1;
            } else if t.is_punct(")") || t.is_punct("]") {
                depth -= 1;
            }
        }
        let mut seen: IndexSet<String> = IndexSet::new();
        for name in option_names {
            if !seen.insert(name.clone()) {
                return Err(invalid_query(format!(
                    "'{name}' is specified more than once in table OPTIONS"
                )));
            }
        }
        Ok(values)
    }

    pub(crate) fn statement(
        &mut self,
        kind: StatementKind,
        statement_type: &str,
        target: Option<TableRef>,
    ) -> Statement {
        Statement::new(
            kind,
            statement_type,
            target,
            None,
            false,
            false,
            false,
            false,
            false,
            None,
            None,
        )
    }

    pub(crate) fn create_table_partitioning(
        &mut self,
        from: i32,
        to: i32,
    ) -> Res<Option<PartitionSpec>> {
        let mut depth = 0;
        let mut partition = -1;
        for i in from..to {
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(") {
                depth += 1;
            } else if token.is_punct(")") {
                depth -= 1;
            } else if depth == 0 && token.is_keyword("PARTITION") {
                let by = self.next_significant(i + 1, to);
                if by >= 0 && self.tokens[by as usize].is_keyword("BY") {
                    partition = self.next_significant(by + 1, to);
                    break;
                }
            }
        }
        if partition < 0 {
            return Ok(None);
        }

        depth = 0;
        let mut end = to;
        for i in partition..to {
            let token = &self.tokens[i as usize];
            if token.is_punct("(") {
                depth += 1;
            } else if token.is_punct(")") {
                depth -= 1;
            } else if depth == 0
                && (token.is_keyword("CLUSTER")
                    || token.is_keyword("OPTIONS")
                    || token.is_keyword("AS"))
            {
                end = i;
                break;
            }
        }
        let expression: String = self.tokens[partition as usize..end as usize]
            .iter()
            .filter(|token| token.kind != Kind::Space)
            .map(|token| token.text.as_str())
            .collect();
        if equals_ignore_case(&expression, "_PARTITIONDATE")
            || equals_ignore_case(&expression, "DATE(_PARTITIONTIME)")
        {
            return Ok(Some(PartitionSpec {
                time_metadata: Some(map_of(&[("type", Value::from("DAY"))])),
                range_metadata: None,
                expression: PartitionExpression::IngestionTime,
            }));
        }

        if let Some(range) = RANGE_PARTITION.captures(&expression) {
            let interval = range.get(4).map_or("1", |m| m.as_str());
            let bounds = map_of(&[
                ("start", Value::from(&range[2])),
                ("end", Value::from(&range[3])),
                ("interval", Value::from(interval)),
            ]);
            return Ok(Some(PartitionSpec {
                time_metadata: None,
                range_metadata: Some(map_of(&[
                    ("field", Value::from(unquote_identifier(&range[1]))),
                    ("range", Value::Object(bounds.into_iter().collect())),
                ])),
                expression: PartitionExpression::RangeBucket,
            }));
        }

        if let Some(truncated) = TRUNC_PARTITION.captures(&expression) {
            let function = truncated[1].to_uppercase();
            let field = unquote_identifier(&truncated[2]);
            let partition_type = truncated[3].to_uppercase();
            let expression_kind = match function.as_str() {
                "TIMESTAMP" => PartitionExpression::TimestampTrunc,
                "DATETIME" => PartitionExpression::DatetimeTrunc,
                _ => PartitionExpression::DateTrunc,
            };
            if expression_kind == PartitionExpression::DateTrunc
                && (partition_type == "HOUR" || partition_type == "DAY")
            {
                return Err(invalid_query(
                    "DATE_TRUNC partitioning supports MONTH or YEAR granularity",
                ));
            }
            if equals_ignore_case(&field, "_PARTITIONTIME") {
                if expression_kind != PartitionExpression::TimestampTrunc {
                    return Err(invalid_query("_PARTITIONTIME must use TIMESTAMP_TRUNC"));
                }
                return Ok(Some(PartitionSpec {
                    time_metadata: Some(map_of(&[("type", Value::from(partition_type))])),
                    range_metadata: None,
                    expression: PartitionExpression::IngestionTime,
                }));
            }
            return Ok(Some(PartitionSpec {
                time_metadata: Some(map_of(&[
                    ("type", Value::from(partition_type)),
                    ("field", Value::from(field)),
                ])),
                range_metadata: None,
                expression: expression_kind,
            }));
        }
        if let Some(date) = DATE_PARTITION.captures(&expression) {
            return Ok(Some(PartitionSpec {
                time_metadata: Some(map_of(&[
                    ("type", Value::from("DAY")),
                    ("field", Value::from(unquote_identifier(&date[1]))),
                ])),
                range_metadata: None,
                expression: PartitionExpression::Date,
            }));
        }
        if IDENTIFIER_PARTITION.is_match(&expression) {
            return Ok(Some(PartitionSpec {
                time_metadata: Some(map_of(&[
                    ("type", Value::from("DAY")),
                    ("field", Value::from(unquote_identifier(&expression))),
                ])),
                range_metadata: None,
                expression: PartitionExpression::BareDate,
            }));
        }
        Err(invalid_query(format!(
            "Unsupported PARTITION BY expression in CREATE TABLE: {expression}"
        )))
    }

    pub(crate) fn create_table_clustering(
        &mut self,
        from: i32,
        to: i32,
    ) -> Res<Option<Vec<String>>> {
        let cluster = self.top_level_keyword(from, to, "CLUSTER");
        if cluster < 0 {
            return Ok(None);
        }
        let by = self.next_significant(cluster + 1, to);
        if by < 0 || !self.tokens[by as usize].is_keyword("BY") {
            return Err(invalid_query("Syntax error: Expected BY after CLUSTER"));
        }
        let options = self.top_level_keyword(by + 1, to, "OPTIONS");
        let end = if options >= 0 { options } else { to };
        let mut fields: Vec<String> = Vec::new();
        let mut start = by + 1;
        let mut depth = 0;
        for index in by + 1..=end {
            let token = if index < end {
                Some(self.tokens[index as usize].clone())
            } else {
                None
            };
            let token_ref = token.as_ref();
            if index == end || depth == 0 && token_ref.is_some_and(|t| t.is_punct(",")) {
                let field = self.significant_2(start, index);
                if field.is_empty() {
                    return Err(invalid_query(
                        "Syntax error: Expected a column name in CLUSTER BY",
                    ));
                }
                if field.len() != 1 || field[0].kind != Kind::Ident && field[0].kind != Kind::Qident
                {
                    return Err(invalid_query(
                        "Entries in the CLUSTER BY clause must be column names",
                    ));
                }
                fields.push(field[0].identifier_text().to_string());
                start = index + 1;
            } else if let Some(t) = token_ref {
                if t.is_punct("(") || t.is_punct("[") {
                    depth += 1;
                } else if t.is_punct(")") || t.is_punct("]") {
                    depth -= 1;
                }
            }
        }
        if fields.len() > 4 {
            return Err(invalid_query(format!(
                "{} clustering fields specified, exceeding the limit of 4.",
                fields.len()
            )));
        }
        Ok(Some(fields))
    }

    pub(crate) fn positional_parameters_before(&mut self, end: i32) -> i32 {
        self.tokens[..end as usize]
            .iter()
            .filter(|t| t.kind == Kind::PositionalParam)
            .count() as i32
    }

    pub(crate) fn dataset_of(&mut self, segments: &[String]) -> Res<String> {
        if segments.len() == 2 {
            if Some(segments[0].as_str()) != self.job_project_id.as_deref() {
                return Err(invalid_query(format!(
                    "Cross-project statements are not supported by the floci BigQuery emulator: {}",
                    segments.join(".")
                )));
            }
            return Ok(segments[1].clone());
        }
        if segments.len() != 1 {
            return Err(invalid_query(format!(
                "Invalid dataset name {}",
                segments.join(".")
            )));
        }
        Ok(segments[0].clone())
    }

    pub(crate) fn run_dml(&mut self, sql: &str) -> Res<Translation> {
        self.prepare(Some(sql))?;
        self.bind_positional_parameters()?;
        self.collect_cte_names()?;
        self.coerce_lowercase_temporal_parameters()?;
        self.type_decimal_literals()?;
        self.cast_numeric_averages()?;
        self.rewrite_typed_array_literals()?;
        self.rewrite_typed_struct_constructors()?;
        self.group_by_select_alias_positions_0()?;
        self.order_by_expression_select_aliases_0()?;
        self.rewrite_array_subscripts()?;
        self.rewrite_select_as_struct()?;
        let sig = self.significant_indexes();
        let first = self.tokens[sig[0] as usize].upper();
        let mut at = 1;
        if (first == "INSERT" || first == "MERGE") && self.keyword_at(&sig, at, "INTO")
            || first == "DELETE" && self.keyword_at(&sig, at, "FROM")
        {
            at += 1;
        }
        let path = self.path_at(&sig, at)?;
        let target = self.resolve_table_1(&path.segments)?;
        let last_segment = path.segments.last().expect("a path has a segment").clone();
        let target_sql = match &target {
            None => quote_ident(&last_segment),
            Some(target) => {
                self.tables.insert(target.clone());
                format!(
                    "{}.{}",
                    quote_ident(&target.dataset_id),
                    quote_ident(&target.table_id)
                )
            }
        };
        let head = match first.as_str() {
            "INSERT" => "INSERT INTO ",
            "DELETE" => "DELETE FROM ",
            "MERGE" => "MERGE INTO ",
            _ => "UPDATE ",
        };
        let mut out = format!("{head}{target_sql}");
        let mut target_alias = match &target {
            Some(target) => target.table_id.clone(),
            None => last_segment,
        };
        let mut rest = path.end;
        let next = self.next_significant(rest, self.tokens.len() as i32);
        if next >= 0 && first != "INSERT" {
            let n = self.tokens[next as usize].clone();
            let mut alias_index = -1;
            if n.is_keyword("AS") {
                alias_index = self.next_significant(next + 1, self.tokens.len() as i32);
            } else if (n.kind == Kind::Ident
                && !NON_ALIAS_KEYWORDS.contains(n.upper().as_str())
                && !n.is_keyword("SET")
                && !n.is_keyword("USING"))
                || n.kind == Kind::Qident
            {
                alias_index = next;
            }
            if alias_index >= 0 {
                let alias = self.tokens[alias_index as usize]
                    .identifier_text()
                    .to_string();
                out.push_str(" AS ");
                out.push_str(&quote_ident(&alias));
                target_alias = alias;
                rest = alias_index + 1;
            }
        }
        if first == "MERGE" {
            self.qualify_not_matched_source_columns(rest, target.as_ref(), &target_alias)?;
        }
        let rendered = self.render(rest, self.tokens.len() as i32)?;
        out.push_str(&rendered);
        if first == "MERGE" {
            out.push_str(" RETURNING merge_action");
        }
        Ok(Translation {
            sql: jtrim(&out).to_string(),
            tables: self.tables.clone(),
            information_schema: self.information_schema.clone(),
            needs_unicode_case_fold: self.needs_unicode_case_fold,
            duplicate_output_names: Vec::new(),
            missing_struct_fields: self.missing_struct_fields.clone(),
            order_by_field_paths: None,
            order_by_types: None,
        })
    }

    pub(crate) fn qualify_not_matched_source_columns(
        &mut self,
        from: i32,
        target: Option<&TableRef>,
        target_alias: &str,
    ) -> Res<()> {
        let source = self.merge_source_alias(from)?;
        let Some(correlation_source) = source.clone().or_else(|| self.merge_unnest_alias.clone())
        else {
            return Ok(());
        };
        let target_columns = target.and_then(|t| (self.columns_of)(t));
        let source_columns = match self.merge_source.clone() {
            None => None,
            Some(merge_source) => (self.columns_of)(&merge_source),
        };
        let mut outer_columns: Option<IndexSet<String>> = None;
        if target_columns.is_some() || source_columns.is_some() {
            let mut columns = IndexSet::new();
            columns.extend(target_columns.iter().flatten().cloned());
            columns.extend(source_columns.iter().flatten().cloned());
            outer_columns = Some(columns);
        }
        let mut scope_names: IndexSet<String> = IndexSet::from([
            correlation_source.to_lowercase(),
            target_alias.to_lowercase(),
        ]);
        if let Some(target) = target {
            scope_names.insert(target.table_id.to_lowercase());
        }
        self.merge_scope = Some(MergeScope {
            names: scope_names,
            columns: outer_columns,
            complete: target_columns.is_some() && source_columns.is_some(),
        });
        let mut columns: Vec<i32> = Vec::new();
        let mut depth = 0;
        let mut case_depth = 0;
        let mut clause_start = -1;
        let mut i = from;
        while i <= self.tokens.len() as i32 {
            let t = self.tokens.get(i as usize).cloned();
            let clause_ends = match &t {
                None => true,
                Some(t) => depth == 0 && case_depth == 0 && t.is_keyword("WHEN"),
            };
            if clause_ends && clause_start >= 0 {
                self.collect_bare_columns_3(clause_start, i, &mut columns)?;
                clause_start = -1;
            }
            let Some(t) = t else {
                break;
            };
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if t.is_keyword("CASE") {
                case_depth += 1;
            } else if t.is_keyword("END") && case_depth > 0 {
                case_depth -= 1;
            } else if depth == 0 && case_depth == 0 && t.is_keyword("WHEN") {
                clause_start = self.not_matched_by_target_body(i);
            }
            i += 1;
        }
        self.merge_scope = None;
        let Some(source) = source else {
            return Ok(());
        };
        for &at in columns.iter().rev() {
            if target_columns.as_ref().is_some_and(|c| {
                !c.contains(
                    self.tokens[at as usize]
                        .identifier_text()
                        .to_lowercase()
                        .as_str(),
                )
            }) {
                continue;
            }
            self.tokens.insert(
                at as usize,
                Token::new(Kind::Punct, ".", Some(".".to_string())),
            );
            self.tokens.insert(
                at as usize,
                Token::new(Kind::Qident, format!("`{source}`"), Some(source.clone())),
            );
        }
        Ok(())
    }

    pub(crate) fn not_matched_by_target_body(&mut self, when: i32) -> i32 {
        let size = self.tokens.len() as i32;
        let not = self.next_significant(when + 1, size);
        if not < 0 || !self.tokens[not as usize].is_keyword("NOT") {
            return -1;
        }
        let matched = self.next_significant(not + 1, size);
        if matched < 0 || !self.tokens[matched as usize].is_keyword("MATCHED") {
            return -1;
        }
        let by = self.next_significant(matched + 1, size);
        if by >= 0 && self.tokens[by as usize].is_keyword("BY") {
            let side = self.next_significant(by + 1, size);
            return if side >= 0 && self.tokens[side as usize].is_keyword("TARGET") {
                side + 1
            } else {
                -1
            };
        }
        matched + 1
    }

    pub(crate) fn merge_source_alias(&mut self, from: i32) -> Res<Option<String>> {
        let mut using = -1;
        let mut depth = 0;
        let mut i = from;
        while (i as usize) < self.tokens.len() && using < 0 {
            let t = &self.tokens[i as usize];
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if depth == 0 && t.is_keyword("USING") {
                using = i;
            }
            i += 1;
        }
        let size = self.tokens.len() as i32;
        let source = if using < 0 {
            -1
        } else {
            self.next_significant(using + 1, size)
        };
        if source < 0 {
            return Ok(None);
        }
        let mut name: Option<String> = None;
        let mut after;
        let unnest_open = if self.tokens[source as usize].is_keyword("UNNEST") {
            self.next_significant(source + 1, size)
        } else {
            -1
        };
        if self.tokens[source as usize].is_punct("(") {
            let close = self.matching_paren(source)?;
            after = self.next_significant(close + 1, size);
        } else if unnest_open >= 0 && self.tokens[unnest_open as usize].is_punct("(") {
            let close = self.matching_paren(unnest_open)?;
            after = self.next_significant(close + 1, size);
            if after >= 0 && {
                let a = &self.tokens[after as usize];
                a.is_keyword("AS")
                    || a.kind == Kind::Qident
                    || (a.kind == Kind::Ident && !a.is_keyword("ON"))
            } {
                let alias = if self.tokens[after as usize].is_keyword("AS") {
                    self.next_significant(after + 1, size)
                } else {
                    after
                };
                self.merge_unnest_alias = if alias >= 0 {
                    Some(self.tokens[alias as usize].identifier_text().to_string())
                } else {
                    None
                };
                return Ok(None);
            }
            self.merge_unnest_source = Some(self.tokens[source as usize].clone());
            self.merge_unnest_name = Some(self.unused_name(MERGE_UNNEST_SOURCE));
            return Ok(self.merge_unnest_name.clone());
        } else {
            let mut last = source;
            let mut segments = path_segments(&self.tokens[last as usize]);
            let mut dot = self.next_significant(last + 1, size);
            while dot >= 0 && self.tokens[dot as usize].is_punct(".") {
                last = self.next_significant(dot + 1, size);
                segments.extend(path_segments(&self.tokens[last as usize]));
                dot = self.next_significant(last + 1, size);
            }
            self.merge_source = self.table_ref_or_null(&segments)?;
            let path = self.tokens[last as usize].identifier_text().to_string();
            name = Some(jsub_from(&path, jlast_index_of(&path, ".") + 1));
            after = dot;
        }
        if after >= 0 && self.tokens[after as usize].is_keyword("AS") {
            after = self.next_significant(after + 1, size);
        }
        if after >= 0 && {
            let a = &self.tokens[after as usize];
            a.kind == Kind::Qident || (a.kind == Kind::Ident && !a.is_keyword("ON"))
        } {
            name = Some(self.tokens[after as usize].identifier_text().to_string());
        }
        Ok(name)
    }

    pub(crate) fn collect_bare_columns_3(
        &mut self,
        from: i32,
        to: i32,
        columns: &mut Vec<i32>,
    ) -> Res<()> {
        self.collect_bare_columns_4(from, to, columns, true)
    }

    pub(crate) fn collect_bare_columns_4(
        &mut self,
        from: i32,
        to: i32,
        columns: &mut Vec<i32>,
        merge_clause: bool,
    ) -> Res<()> {
        let mut calls: Vec<String> = Vec::new();
        let mut argument_indexes: Vec<i32> = Vec::new();
        let mut in_insert = false;
        let mut i = from - 1;
        loop {
            i += 1;
            if i >= to {
                break;
            }
            let t = self.tokens[i as usize].clone();
            if merge_clause && t.is_keyword("INSERT") {
                in_insert = true;
                let open = self.next_significant(i + 1, to);
                if open >= 0 && self.tokens[open as usize].is_punct("(") {
                    i = self.matching_paren(open)?;
                }
                continue;
            }
            if t.is_punct("(") {
                let first = self.next_significant(i + 1, to);
                if first >= 0
                    && (self.tokens[first as usize].is_keyword("SELECT")
                        || self.tokens[first as usize].is_keyword("WITH"))
                {
                    let close = self.matching_paren(i)?;
                    let clause = if in_insert { "INSERT" } else { "WHEN" };
                    if let Some(scope) = self.merge_scope.clone() {
                        let scope_columns = if scope.complete {
                            scope.columns.as_ref()
                        } else {
                            None
                        };
                        if self.is_in_subquery_of_an_expression(i, &scope.names, scope_columns)? {
                            return Err(invalid_query(format!(
                                "Correlated Subquery is unsupported in {clause} clause."
                            )));
                        }
                    }
                    self.reject_correlated_subquery(i, close, clause)?;
                    i = close;
                    continue;
                }
                let callee = self.previous_significant_index(i);
                calls.push(
                    if callee >= 0 && self.tokens[callee as usize].kind == Kind::Ident {
                        self.tokens[callee as usize].upper()
                    } else {
                        String::new()
                    },
                );
                argument_indexes.push(0);
                continue;
            }
            if t.is_punct("[") {
                calls.push(String::new());
                argument_indexes.push(0);
                continue;
            }
            if t.is_punct(")") || t.is_punct("]") {
                calls.pop();
                argument_indexes.pop();
                continue;
            }
            if t.is_punct(",") && !argument_indexes.is_empty() {
                if let Some(last) = argument_indexes.last_mut() {
                    *last += 1;
                }
                continue;
            }
            if t.is_keyword("ARRAY") || t.is_keyword("STRUCT") || t.is_keyword("RANGE") {
                let open = self.next_significant(i + 1, to);
                if open >= 0 && self.tokens[open as usize].is_punct("<") {
                    i = self.closing_angle(open, to);
                }
                continue;
            }
            let upper = t.upper();
            let name = if t.kind == Kind::Qident {
                !t.val().contains('.')
            } else {
                t.kind == Kind::Ident
                    && !GOOGLESQL_RESERVED.contains(upper.as_str())
                    && !NON_ALIAS_KEYWORDS.contains(upper.as_str())
                    && !(merge_clause && MERGE_CLAUSE_WORDS.contains(upper.as_str()))
            };
            if !name {
                continue;
            }
            let next = self.next_significant(i + 1, self.tokens.len() as i32);
            let n = if next >= 0 {
                Some(self.tokens[next as usize].clone())
            } else {
                None
            };
            if n.as_ref().is_some_and(|n| {
                n.is_punct("(")
                    || n.is_punct(".")
                    || n.is_punct("=>")
                    || n.kind == Kind::String
                    || n.kind == Kind::Bytes
                    || n.is_keyword("FROM")
            }) {
                continue;
            }
            if t.kind == Kind::Ident && PARENLESS_FUNCTIONS.contains(upper.as_str()) {
                continue;
            }
            let previous = self.previous_significant_index(i);
            let p = if previous >= 0 {
                Some(self.tokens[previous as usize].clone())
            } else {
                None
            };
            if p.as_ref().is_some_and(|p| {
                p.is_punct(".") || p.is_keyword("AS") || p.is_keyword("AT") || ends_merge_operand(p)
            }) {
                continue;
            }
            if t.is_keyword("ZONE") && p.as_ref().is_some_and(|p| p.is_keyword("TIME")) {
                continue;
            }
            let call = calls.last().map(String::as_str);
            let part_argument = call.and_then(|c| DATE_PART_ARGUMENT.get(c).copied());
            let date_part_argument = part_argument.is_some_and(|part| {
                *argument_indexes
                    .last()
                    .expect("a call has an argument index")
                    == part
            }) && p.as_ref().is_some_and(|p| p.is_punct(","))
                && n.as_ref()
                    .is_some_and(|n| n.is_punct(")") || n.is_punct(","));
            let interval_range_end = p.as_ref().is_some_and(|p| p.is_keyword("TO"))
                && DATE_PART_NAMES.contains(upper.as_str());
            if call == Some("WEEK") || date_part_argument || interval_range_end {
                continue;
            }
            columns.push(i);
        }
        Ok(())
    }

    pub(crate) fn unused_name(&mut self, base: &str) -> String {
        let mut used: IndexSet<String> = IndexSet::new();
        for t in &self.tokens {
            if t.kind == Kind::Ident || t.kind == Kind::Qident {
                for part in t.identifier_text().split('.') {
                    used.insert(part.to_lowercase());
                }
            }
        }
        let mut name = base.to_string();
        let mut n = 1;
        while used.contains(name.as_str()) {
            name = format!("{base}_{n}");
            n += 1;
        }
        name
    }

    pub(crate) fn reject_correlated_subquery(
        &mut self,
        open: i32,
        close: i32,
        clause: &str,
    ) -> Res<()> {
        let Some(scope) = self.merge_scope.take() else {
            return Ok(());
        };
        let columns = scope.columns.as_ref();
        let result = self.reject_correlated_query(open, close, clause, &scope.names, columns);
        self.merge_scope = Some(scope);
        result
    }

    pub(crate) fn reject_correlated_query(
        &mut self,
        open: i32,
        close: i32,
        clause: &str,
        outer_names: &IndexSet<String>,
        outer_columns: Option<&IndexSet<String>>,
    ) -> Res<()> {
        let mut local_names: IndexSet<String> = IndexSet::new();
        let mut local_columns: IndexSet<String> = IndexSet::new();
        let mut aliases: IndexSet<String> = IndexSet::new();
        let mut from_items: IndexSet<i32> = IndexSet::new();
        let mut nested: Vec<(i32, i32)> = Vec::new();
        let first = self.next_significant(open + 1, close);
        let mut known = first < 0 || !self.tokens[first as usize].is_keyword("WITH");
        let mut seen_from = false;
        let mut in_from = false;
        let mut aliases_visible_from = -1;
        let mut item_start = -1;
        let mut depth = 0;
        let mut k = open;
        loop {
            k += 1;
            if k >= close {
                break;
            }
            let t = self.tokens[k as usize].clone();
            if t.is_punct("(") {
                let inner = self.next_significant(k + 1, close);
                if inner >= 0
                    && (self.tokens[inner as usize].is_keyword("SELECT")
                        || self.tokens[inner as usize].is_keyword("WITH"))
                {
                    let end = self.matching_paren(k)?;
                    nested.push((k, end));
                    k = end;
                } else {
                    depth += 1;
                }
                continue;
            }
            if t.is_punct(")") {
                depth -= 1;
                continue;
            }
            if depth != 0 {
                continue;
            }
            if !seen_from && t.is_keyword("SELECT") {
                item_start = k;
                continue;
            }
            if !seen_from && item_start >= 0 && (t.is_punct(",") || t.is_keyword("FROM")) {
                self.record_implicit_alias(item_start, k, &mut aliases);
                item_start = if t.is_punct(",") { k } else { -1 };
                if t.is_punct(",") {
                    continue;
                }
            }
            if t.is_keyword("FROM") || t.is_keyword("JOIN") || (in_from && t.is_punct(",")) {
                seen_from = true;
                in_from = true;
                let item = self.next_significant(k + 1, close);
                known &= self.from_item(
                    item,
                    close,
                    &mut local_names,
                    &mut local_columns,
                    &mut from_items,
                )?;
            } else if t.kind == Kind::Ident && FROM_CLAUSE_ENDS.contains(t.upper().as_str()) {
                in_from = false;
                if aliases_visible_from < 0 && ALIAS_CLAUSES.contains(t.upper().as_str()) {
                    aliases_visible_from = k;
                }
            } else if !seen_from && t.is_keyword("AS") {
                let alias = self.next_significant(k + 1, close);
                if alias >= 0
                    && matches!(self.tokens[alias as usize].kind, Kind::Ident | Kind::Qident)
                {
                    aliases.insert(self.tokens[alias as usize].identifier_text().to_lowercase());
                }
            }
        }
        if !seen_from && item_start >= 0 {
            self.record_implicit_alias(item_start, close, &mut aliases);
        }
        let mut visible: IndexSet<String> = outer_names
            .iter()
            .filter(|n| !local_names.contains(n.as_str()))
            .cloned()
            .collect();
        let mut operand_names: IndexSet<String> = outer_names.clone();
        operand_names.extend(local_names.iter().cloned());
        let mut enclosing_columns: Option<IndexSet<String>> = None;
        if let Some(outer) = outer_columns
            && known
        {
            let mut columns = outer.clone();
            columns.extend(local_columns.iter().cloned());
            enclosing_columns = Some(columns);
        }
        for &(sub_open, _) in &nested {
            if self.is_in_subquery_of_an_expression(sub_open, &operand_names, None)? {
                return Err(invalid_query(format!(
                    "Correlated Subquery is unsupported in {clause} clause."
                )));
            }
        }
        let mut next_nested = 0;
        let mut k = open;
        loop {
            k += 1;
            if k >= close {
                break;
            }
            if next_nested < nested.len() && k == nested[next_nested].0 {
                k = nested[next_nested].1;
                next_nested += 1;
                continue;
            }
            let t = self.tokens[k as usize].clone();
            if from_items.contains(&k) || (t.kind != Kind::Ident && t.kind != Kind::Qident) {
                continue;
            }
            let previous = self.previous_significant_index(k);
            if previous >= 0 && self.tokens[previous as usize].is_punct(".") {
                continue;
            }
            let mut qualifier: Option<String> = None;
            if t.kind == Kind::Qident && t.val().contains('.') {
                qualifier = Some(jsub(t.val(), 0, jindex_of(t.val(), ".", 0)));
            } else {
                let next = self.next_significant(k + 1, close);
                if next >= 0 && self.tokens[next as usize].is_punct(".") {
                    qualifier = Some(t.identifier_text().to_string());
                }
            }
            if qualifier.is_some_and(|q| visible.contains(q.to_lowercase().as_str())) {
                return Err(invalid_query(format!(
                    "Correlated Subquery is unsupported in {clause} clause."
                )));
            }
        }
        if let Some(outer) = outer_columns
            && known
        {
            let mut bare: Vec<i32> = Vec::new();
            self.collect_bare_columns_3(open + 1, close, &mut bare)?;
            for k in bare {
                let name = self.tokens[k as usize].identifier_text().to_lowercase();
                let alias = aliases.contains(name.as_str())
                    && aliases_visible_from >= 0
                    && k > aliases_visible_from;
                if !from_items.contains(&k)
                    && outer.contains(name.as_str())
                    && !local_columns.contains(name.as_str())
                    && !alias
                {
                    return Err(invalid_query(format!(
                        "Correlated Subquery is unsupported in {clause} clause."
                    )));
                }
            }
        }
        visible.extend(local_names);
        for (sub_open, sub_close) in nested {
            self.reject_correlated_query(
                sub_open,
                sub_close,
                clause,
                &visible,
                enclosing_columns.as_ref(),
            )?;
        }
        Ok(())
    }

    pub(crate) fn is_in_subquery_of_an_expression(
        &mut self,
        open: i32,
        names: &IndexSet<String>,
        columns: Option<&IndexSet<String>>,
    ) -> Res<bool> {
        let in_index = self.previous_significant_index(open);
        if in_index < 0 || !self.tokens[in_index as usize].is_keyword("IN") {
            return Ok(false);
        }
        let mut end = self.previous_significant_index(in_index);
        if end >= 0 && self.tokens[end as usize].is_keyword("NOT") {
            end = self.previous_significant_index(end);
        }
        if end < 0 {
            return Ok(false);
        }
        let mut start = 0;
        let mut depth = 0;
        let mut k = end;
        while k >= 0 {
            let t = &self.tokens[k as usize];
            if t.is_punct(")") || t.is_punct("]") {
                depth += 1;
            } else if t.is_punct("(") || t.is_punct("[") {
                if depth == 0 {
                    start = k + 1;
                    break;
                }
                depth -= 1;
            } else if depth == 0
                && (t.is_punct(",")
                    || (t.kind == Kind::Punct
                        && !t.text.is_empty()
                        && t.text.chars().all(|c| matches!(c, '=' | '<' | '>' | '!')))
                    || (t.kind == Kind::Ident
                        && IN_OPERAND_BOUNDARIES.contains(t.upper().as_str())))
            {
                start = k + 1;
                break;
            }
            k -= 1;
        }
        for k in start..=end {
            let t = self.tokens[k as usize].clone();
            if t.kind != Kind::Ident && t.kind != Kind::Qident {
                continue;
            }
            let previous = self.previous_significant_index(k);
            if previous >= 0 && self.tokens[previous as usize].is_punct(".") {
                continue;
            }
            let mut qualifier: Option<String> = None;
            if t.kind == Kind::Qident && t.val().contains('.') {
                qualifier = Some(jsub(t.val(), 0, jindex_of(t.val(), ".", 0)));
            } else {
                let next = self.next_significant(k + 1, end + 1);
                if next >= 0 && self.tokens[next as usize].is_punct(".") {
                    qualifier = Some(t.identifier_text().to_string());
                }
            }
            if qualifier.is_some_and(|q| names.contains(q.to_lowercase().as_str())) {
                return Ok(true);
            }
        }
        let mut bare: Vec<i32> = Vec::new();
        let scope = self.merge_scope.take();
        let result = self.collect_bare_columns_4(start, end + 1, &mut bare, false);
        self.merge_scope = scope;
        result?;
        for k in bare {
            if columns.is_none_or(|c| {
                c.contains(
                    self.tokens[k as usize]
                        .identifier_text()
                        .to_lowercase()
                        .as_str(),
                )
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn record_implicit_alias(
        &mut self,
        start: i32,
        end: i32,
        aliases: &mut IndexSet<String>,
    ) {
        let last = self.previous_significant_index(end);
        if last <= start {
            return;
        }
        let alias = self.tokens[last as usize].clone();
        let name = alias.kind == Kind::Qident
            || (alias.kind == Kind::Ident
                && !GOOGLESQL_RESERVED.contains(alias.upper().as_str())
                && !NON_ALIAS_KEYWORDS.contains(alias.upper().as_str()));
        let previous = self.previous_significant_index(last);
        if !name || previous <= start {
            return;
        }
        let p = &self.tokens[previous as usize];
        if !p.is_punct(".") && !p.is_keyword("AS") && (ends_merge_operand(p) || p.is_keyword("END"))
        {
            aliases.insert(alias.identifier_text().to_lowercase());
        }
    }

    pub(crate) fn from_item(
        &mut self,
        item: i32,
        close: i32,
        names: &mut IndexSet<String>,
        columns: &mut IndexSet<String>,
        from_items: &mut IndexSet<i32>,
    ) -> Res<bool> {
        if item < 0 {
            return Ok(false);
        }
        let t = self.tokens[item as usize].clone();
        let mut end;
        let known;
        let inner = if t.is_punct("(") {
            self.next_significant(item + 1, close)
        } else {
            -1
        };
        if inner >= 0
            && !self.tokens[inner as usize].is_keyword("SELECT")
            && !self.tokens[inner as usize].is_keyword("WITH")
        {
            end = self.matching_paren(item)?;
            known = self.joined_items(item, end, names, columns, from_items)?;
        } else if t.is_punct("(") || t.is_keyword("UNNEST") {
            let paren = if t.is_punct("(") {
                item
            } else {
                self.next_significant(item + 1, close)
            };
            if paren < 0 || !self.tokens[paren as usize].is_punct("(") {
                return Ok(false);
            }
            end = self.matching_paren(paren)?;
            known = false;
        } else if t.kind == Kind::Ident || t.kind == Kind::Qident {
            let mut segments = path_segments(&t);
            end = item;
            from_items.insert(item);
            let mut dot = self.next_significant(end + 1, close);
            while dot >= 0 && self.tokens[dot as usize].is_punct(".") {
                let part = self.next_significant(dot + 1, close);
                if part < 0 {
                    break;
                }
                end = part;
                from_items.insert(part);
                segments.extend(path_segments(&self.tokens[part as usize]));
                dot = self.next_significant(end + 1, close);
            }
            names.insert(
                segments
                    .last()
                    .expect("a path has a segment")
                    .to_lowercase(),
            );
            let reference = self.table_ref_or_null(&segments)?;
            let table_columns = reference.and_then(|r| (self.columns_of)(&r));
            known = table_columns.is_some();
            if let Some(table_columns) = table_columns {
                columns.extend(table_columns);
            }
        } else {
            return Ok(false);
        }
        let mut alias = self.next_significant(end + 1, close);
        if alias >= 0 && self.tokens[alias as usize].is_keyword("AS") {
            alias = self.next_significant(alias + 1, close);
        }
        if alias >= 0 && {
            let a = &self.tokens[alias as usize];
            a.kind == Kind::Qident
                || (a.kind == Kind::Ident
                    && !GOOGLESQL_RESERVED.contains(a.upper().as_str())
                    && !NON_ALIAS_KEYWORDS.contains(a.upper().as_str()))
        } {
            from_items.insert(alias);
            names.insert(self.tokens[alias as usize].identifier_text().to_lowercase());
        }
        Ok(known)
    }

    pub(crate) fn joined_items(
        &mut self,
        open: i32,
        close: i32,
        names: &mut IndexSet<String>,
        columns: &mut IndexSet<String>,
        from_items: &mut IndexSet<i32>,
    ) -> Res<bool> {
        let first = self.next_significant(open + 1, close);
        let mut known = self.from_item(first, close, names, columns, from_items)?;
        let mut depth = 0;
        for k in open + 1..close {
            let t = self.tokens[k as usize].clone();
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if depth == 0 && (t.is_keyword("JOIN") || t.is_punct(",")) {
                let item = self.next_significant(k + 1, close);
                known &= self.from_item(item, close, names, columns, from_items)?;
            }
        }
        Ok(known)
    }

    pub(crate) fn table_ref_or_null(&mut self, segments: &[String]) -> Res<Option<TableRef>> {
        match self.resolve_table_1(segments) {
            Ok(reference) => Ok(reference),
            Err(_) => Ok(None),
        }
    }

    pub(crate) fn previous_significant_index(&mut self, index: i32) -> i32 {
        let mut k = index - 1;
        while k >= 0 {
            let kind = self.tokens[k as usize].kind;
            if kind != Kind::Space && kind != Kind::Raw {
                return k;
            }
            k -= 1;
        }
        -1
    }

    pub(crate) fn closing_angle(&mut self, open: i32, to: i32) -> i32 {
        let mut depth = 0;
        for i in open..to {
            let t = &self.tokens[i as usize];
            if t.is_punct("<") {
                depth += 1;
            } else if t.is_punct(">") {
                depth -= 1;
            } else if t.is_punct(">>") {
                depth -= 2;
            }
            if depth <= 0 {
                return i;
            }
        }
        to - 1
    }
}

pub(crate) fn ends_array_operand(t: &Tok) -> bool {
    t.kind == Kind::Qident
        || t.kind == Kind::NamedParam
        || t.kind == Kind::PositionalParam
        || t.is_punct(")")
        || t.is_punct("]")
        || (t.kind == Kind::Ident
            && !GOOGLESQL_RESERVED.contains(t.upper().as_str())
            && !NON_ALIAS_KEYWORDS.contains(t.upper().as_str()))
}

pub(crate) fn read_option(
    item: &[Tok],
    values: &mut IndexMap<String, Value>,
    positional_before: i32,
    context: OptionContext,
) -> Res<()> {
    if item.len() < 3 || item[0].kind != Kind::Ident || !item[1].is_punct("=") {
        return Err(invalid_query(
            "Syntax error: Expected an option assignment in OPTIONS",
        ));
    }
    let name = item[0].text.to_lowercase();
    let value = &item[2..];
    let null_value = value.len() == 1 && value[0].is_keyword("NULL");
    if UNSUPPORTED_TABLE_OPTIONS.contains(name.as_str()) {
        if context != OptionContext::CreateTable || !BIGQUERY_TABLE_OPTIONS.contains(name.as_str())
        {
            return Err(invalid_query(format!(
                "Option {name} is not supported by the floci BigQuery emulator yet."
            )));
        }
        if !null_value {
            read_big_query_table_option(&name, value, values);
        }
        return Ok(());
    }
    if !ALTERABLE_OPTIONS.contains(name.as_str()) {
        return Err(invalid_query(format!("Unknown option: {name}")));
    }
    if null_value {
        values.insert(name, Value::Null);
        return Ok(());
    }
    let option = match name.as_str() {
        "description" | "friendly_name" => {
            if is_literal(value) {
                Value::String(string_option(&name, value)?)
            } else {
                option_value(option_expression(&name, value, positional_before)?)
            }
        }
        "labels" => Value::Object(
            labels_option(value)?
                .into_iter()
                .map(|(k, v)| (k, Value::String(v)))
                .collect(),
        ),
        "expiration_timestamp" => {
            if is_literal(value) || is_timestamp_literal(value) || context == OptionContext::Copy {
                Value::from(timestamp_option(value)?)
            } else {
                option_value(option_expression(&name, value, positional_before)?)
            }
        }
        _ => panic!("Unhandled ALTER TABLE option: {name}"),
    };
    values.insert(name, option);
    Ok(())
}

fn option_value(expression: OptionExpression) -> Value {
    serde_json::to_value(expression).expect("OptionExpression serializes")
}

pub(crate) fn read_big_query_table_option(
    name: &str,
    value: &[Tok],
    values: &mut IndexMap<String, Value>,
) {
    match name {
        "require_partition_filter" => {
            if value.len() == 1 && value[0].is_keyword("TRUE") {
                values.insert(name.to_string(), Value::Bool(true));
            } else if value.len() == 1 && value[0].is_keyword("FALSE") {
                values.insert(name.to_string(), Value::Bool(false));
            }
        }
        "partition_expiration_days" => {
            if let Some(days) = numeric_option(value) {
                let number: serde_json::Number = days.parse().expect("BigDecimal text is a JSON number");
                values.insert(name.to_string(), Value::Number(number));
            }
        }
        "kms_key_name"
            if value.len() == 1 && value[0].kind == Kind::String => {
                values.insert(name.to_string(), Value::from(value[0].val()));
            }
        _ => {}
    }
}

pub(crate) fn numeric_option(value: &[Tok]) -> Option<String> {
    let text = if value.len() == 1 && value[0].kind == Kind::Number {
        value[0].text.clone()
    } else if value.len() == 2
        && (value[0].is_punct("-") || value[0].is_punct("+"))
        && value[1].kind == Kind::Number
    {
        format!("{}{}", value[0].text, value[1].text)
    } else {
        return None;
    };
    let (negative, digits, scale) = parse_big_decimal(&text)?;
    Some(big_decimal_string(negative, &digits, scale))
}

fn big_decimal_string(negative: bool, digits: &str, scale: i64) -> String {
    let coefficient = digits.trim_start_matches('0');
    let coefficient = if coefficient.is_empty() { "0" } else { coefficient };
    let sign = if negative && coefficient != "0" { "-" } else { "" };
    let len = coefficient.len() as i64;
    let adjusted = len - 1 - scale;
    if scale >= 0 && adjusted >= -6 {
        if scale == 0 {
            return format!("{sign}{coefficient}");
        }
        if len > scale {
            let (whole, fraction) = coefficient.split_at((len - scale) as usize);
            return format!("{sign}{whole}.{fraction}");
        }
        return format!("{sign}0.{}{coefficient}", "0".repeat((scale - len) as usize));
    }
    let (first, rest) = coefficient.split_at(1);
    let point = if rest.is_empty() { String::new() } else { format!(".{rest}") };
    let exp_sign = if adjusted >= 0 { "+" } else { "" };
    format!("{sign}{first}{point}E{exp_sign}{adjusted}")
}

pub(crate) fn is_literal(value: &[Tok]) -> bool {
    value.len() == 1
        && (value[0].kind == Kind::String
            || value[0].kind == Kind::Number
            || value[0].kind == Kind::Bytes
            || value[0].is_keyword("TRUE")
            || value[0].is_keyword("FALSE"))
}

pub(crate) fn is_timestamp_literal(value: &[Tok]) -> bool {
    value.len() == 2 && value[0].is_keyword("TIMESTAMP") && value[1].kind == Kind::String
}

pub(crate) fn option_expression(
    name: &str,
    value: &[Tok],
    first_parameter: i32,
) -> Res<OptionExpression> {
    if value.iter().any(|t| t.is_keyword("SELECT")) {
        return Err(invalid_query(format!(
            "Expected constant expression but found unsupported statement or clause; failed to evaluate '{name}' in table OPTIONS"
        )));
    }
    let mut depth = 0;
    for (k, t) in value.iter().enumerate() {
        let distinct_from = t.is_keyword("FROM") && k > 0 && value[k - 1].is_keyword("DISTINCT");
        if t.is_punct("(") || t.is_punct("[") {
            depth += 1;
        } else if t.is_punct(")") || t.is_punct("]") {
            depth -= 1;
        } else if depth == 0
            && !distinct_from
            && (t.is_keyword("FROM")
                || t.kind == Kind::Ident && CLAUSE_END_KEYWORDS.contains(t.upper().as_str()))
        {
            return Err(invalid_query(format!(
                "Syntax error: Expected \")\" but got keyword {}",
                t.upper()
            )));
        }
    }
    let sql = value
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let parameter_count = value
        .iter()
        .filter(|t| t.kind == Kind::PositionalParam)
        .count() as i32;
    Ok(OptionExpression {
        sql,
        first_parameter,
        parameter_count,
    })
}

pub(crate) fn string_option(name: &str, value: &[Tok]) -> Res<String> {
    if value.len() == 1 && value[0].kind == Kind::String {
        return Ok(value[0].val().to_string());
    }
    Err(invalid_query(format!(
        "Option {name} value has type {} which cannot be coerced to expected type STRING",
        literal_type(value)
    )))
}

pub(crate) fn literal_type(value: &[Tok]) -> String {
    if value.len() == 1 {
        let t = &value[0];
        if t.kind == Kind::Number {
            return if t.text.contains('.') || t.text.to_lowercase().contains('e') {
                "FLOAT64".to_string()
            } else {
                "INT64".to_string()
            };
        }
        if t.is_keyword("TRUE") || t.is_keyword("FALSE") {
            return "BOOL".to_string();
        }
        if t.kind == Kind::Bytes {
            return "BYTES".to_string();
        }
    }
    "an expression the floci BigQuery emulator does not evaluate in OPTIONS".to_string()
}

pub(crate) fn labels_option(value: &[Tok]) -> Res<IndexMap<String, String>> {
    const INVALID: &str = "Option labels value must be an ARRAY<STRUCT<STRING, STRING>> literal";
    for k in 0..value.len().saturating_sub(1) {
        if value[k].kind == Kind::Ident
            && !value[k].is_keyword("STRUCT")
            && value[k + 1].is_punct("(")
        {
            return Err(invalid_query(
                "Found unsupported function call 'ARRAY[...]'; failed to evaluate 'labels' in table OPTIONS",
            ));
        }
    }
    if value.is_empty() || !value[0].is_punct("[") || !value[value.len() - 1].is_punct("]") {
        return Err(invalid_query(INVALID));
    }
    let mut labels: IndexMap<String, String> = IndexMap::new();
    let mut pair: Vec<String> = Vec::new();
    let mut after_tuple = false;
    for k in 1..value.len() as i32 - 1 {
        let t = &value[k as usize];
        let tuple_start = t.is_keyword("STRUCT")
            || (t.is_punct("(") && !value[(k - 1) as usize].is_keyword("STRUCT"));
        if tuple_start && after_tuple {
            return Err(invalid_query(INVALID));
        }
        if t.kind == Kind::String {
            pair.push(t.val().to_string());
        } else if t.is_punct(")") {
            if pair.len() != 2 {
                return Err(invalid_query(INVALID));
            }
            labels.insert(pair[0].clone(), pair[1].clone());
            pair.clear();
            after_tuple = true;
        } else if t.is_punct(",") && pair.is_empty() && !tuple_open(value, k) {
            if !after_tuple {
                return Err(invalid_query(INVALID));
            }
            after_tuple = false;
        } else if !(t.is_punct("(")
            || t.is_punct(",")
            || t.is_keyword("STRUCT")
            || t.is_keyword("AS")
            || (t.kind == Kind::Ident && k > 0 && value[(k - 1) as usize].is_keyword("AS")))
        {
            return Err(invalid_query(INVALID));
        }
    }
    if !pair.is_empty() || (!labels.is_empty() && !after_tuple) {
        return Err(invalid_query(INVALID));
    }
    Ok(labels)
}

pub(crate) fn tuple_open(value: &[Tok], index: i32) -> bool {
    let mut depth = 0;
    for k in 1..index {
        if value[k as usize].is_punct("(") {
            depth += 1;
        } else if value[k as usize].is_punct(")") {
            depth -= 1;
        }
    }
    depth > 0
}

pub(crate) fn timestamp_option(value: &[Tok]) -> Res<i64> {
    let literal = if value.len() == 2 && value[0].is_keyword("TIMESTAMP") {
        Some(&value[1])
    } else if value.len() == 1 {
        Some(&value[0])
    } else {
        None
    };
    let Some(literal) = literal.filter(|l| l.kind == Kind::String) else {
        return Err(invalid_query(format!(
            "Option expiration_timestamp value has type {} which cannot be coerced to expected type TIMESTAMP",
            literal_type(value)
        )));
    };
    let mut text = jtrim(literal.val()).to_string();
    if text.ends_with(" UTC") {
        text = jsub(&text, 0, jlen(&text) - 4);
    }
    if DATE_ONLY.is_match(&text) {
        text.push_str(" 00:00:00");
    }
    match timestamp_text_millis(&text) {
        Some(millis) => Ok(millis),
        None => {
            let reason = if value.len() == 2 {
                "Invalid TIMESTAMP literal".to_string()
            } else {
                format!(
                    "Could not cast literal \"{}\" to type TIMESTAMP",
                    literal.val()
                )
            };
            Err(invalid_query(format!(
                "{reason}; failed to set 'expiration_timestamp' in OPTIONS()"
            )))
        }
    }
}

fn timestamp_text_millis(text: &str) -> Option<i64> {
    let Some(m) = DUCK_TIMESTAMP.captures(jtrim(text)) else {
        return big_decimal_millis(text);
    };
    let year_text = &m[1];
    let (negative, year_digits) = match year_text.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, year_text),
    };
    if !negative && year_digits.len() != 4 || year_digits.len() > 10 {
        return None;
    }
    let magnitude: i64 = year_digits.parse().ok()?;
    if negative && magnitude == 0 || magnitude > 999_999_999 {
        return None;
    }
    let year = if negative { -magnitude } else { magnitude };
    let month: i64 = m[2].parse().ok()?;
    let day: i64 = m[3].parse().ok()?;
    let hour: i64 = m[4].parse().ok()?;
    let minute: i64 = m[5].parse().ok()?;
    let second: i64 = m[6].parse().ok()?;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let fraction = m.get(7).map_or("", |f| f.as_str());
    if fraction.len() > 9 {
        return None;
    }
    let nanos: i64 = format!("{fraction:0<9}").parse().ok()?;
    let offset_seconds = match m.get(8).map(|o| o.as_str()) {
        None | Some("Z") => 0,
        Some(offset) => {
            let digits = offset[1..].replace(':', "");
            let hh: i64 = digits[0..2].parse().ok()?;
            let mm: i64 = if digits.len() >= 4 {
                digits[2..4].parse().ok()?
            } else {
                0
            };
            if hh > 18 || mm > 59 || hh * 3600 + mm * 60 > 18 * 3600 {
                return None;
            }
            let total = hh * 3600 + mm * 60;
            if offset.starts_with('-') {
                -total
            } else {
                total
            }
        }
    };
    let epoch_second =
        days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second
            - offset_seconds;
    let micros = epoch_second
        .checked_mul(1_000_000)?
        .checked_add(nanos / 1_000)?;
    Some(micros / 1_000)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn parse_big_decimal(text: &str) -> Option<(bool, String, i64)> {
    let m = BIG_DECIMAL.captures(text)?;
    let integer = m.get(2).map_or("", |g| g.as_str());
    let fraction = m.get(3).map_or("", |g| g.as_str());
    if integer.is_empty() && fraction.is_empty() {
        return None;
    }
    let exponent: i64 = match m.get(4) {
        Some(e) => e.as_str().parse::<i32>().ok()?.into(),
        None => 0,
    };
    let scale = fraction.len() as i64 - exponent;
    if scale < i64::from(i32::MIN) || scale > i64::from(i32::MAX) {
        return None;
    }
    Some((&m[1] == "-", format!("{integer}{fraction}"), scale))
}

fn big_decimal_millis(text: &str) -> Option<i64> {
    let (negative, digits, scale) = parse_big_decimal(text)?;
    let scale = scale - 3;
    let kept = if scale > 0 {
        let keep = digits.len() as i64 - scale;
        if keep <= 0 {
            ""
        } else {
            &digits[..keep as usize]
        }
    } else {
        digits.as_str()
    };
    let mut value: u64 = 0;
    for d in kept.bytes() {
        value = value.wrapping_mul(10).wrapping_add(u64::from(d - b'0'));
    }
    if scale < 0 {
        for _ in 0..(-scale).min(64) {
            value = value.wrapping_mul(10);
        }
    }
    let value = if negative {
        value.wrapping_neg()
    } else {
        value
    };
    Some(value as i64)
}

pub(crate) fn unquote_identifier(identifier: &str) -> String {
    if identifier.starts_with('`') && identifier.ends_with('`') {
        jsub(identifier, 1, jlen(identifier) - 1).replace("``", "`")
    } else {
        identifier.to_string()
    }
}

pub(crate) fn path_segments(t: &Tok) -> Vec<String> {
    if t.kind == Kind::Qident {
        t.val().split('.').map(str::to_string).collect()
    } else {
        vec![t.text.clone()]
    }
}

pub(crate) fn ends_merge_operand(t: &Tok) -> bool {
    t.kind == Kind::Number
        || t.kind == Kind::String
        || t.kind == Kind::Qident
        || t.is_punct(")")
        || t.is_punct("]")
        || (t.kind == Kind::Ident
            && !GOOGLESQL_RESERVED.contains(t.upper().as_str())
            && !NON_ALIAS_KEYWORDS.contains(t.upper().as_str())
            && !MERGE_CLAUSE_WORDS.contains(t.upper().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_helpers_follow_java() {
        assert_eq!(
            timestamp_text_millis("2024-01-02 03:04:05.123+00"),
            Some(1_704_164_645_123)
        );
        assert_eq!(
            timestamp_text_millis("1970-01-01 00:00:00-01:30"),
            Some(5_400_000)
        );
        assert_eq!(timestamp_text_millis("2023-02-29 00:00:00"), None);
        assert_eq!(timestamp_text_millis("12345-01-01 00:00:00"), None);
        assert_eq!(timestamp_text_millis("1.5"), Some(1500));
        assert_eq!(timestamp_text_millis("-0.0015"), Some(-1));
        assert_eq!(timestamp_text_millis("abc"), None);
        assert_eq!(big_decimal_millis("1e100"), Some(0));
        assert!(parse_big_decimal("+.5e-3").is_some() && parse_big_decimal(".").is_none());
        assert_eq!(unquote_identifier("`a``b`"), "a`b");
    }
}
