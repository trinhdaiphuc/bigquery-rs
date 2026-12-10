use super::*;

use crate::bq::meta::{quote_ident, quote_literal};

pub(crate) fn is_typed_literal(upper: &str) -> bool {
    matches!(
        upper,
        "TIMESTAMP" | "DATETIME" | "DATE" | "TIME" | "NUMERIC" | "BIGNUMERIC" | "JSON"
    )
}

pub(crate) fn typed_literal(r#type: &str, value: &str) -> String {
    let literal = quote_literal(value);
    match r#type {
        "TIMESTAMP" => format!("CAST({literal} AS TIMESTAMPTZ)"),
        "DATETIME" => format!("CAST({literal} AS TIMESTAMP)"),
        "DATE" => format!("CAST({literal} AS DATE)"),
        "TIME" => format!("CAST({literal} AS TIME)"),
        "JSON" => format!("CAST({literal} AS JSON)"),
        _ => format!("CAST({literal} AS DECIMAL(38,9))"),
    }
}

pub(crate) fn bytes_hex(value: &str) -> Res<String> {
    let mut hex = String::with_capacity(value.len() * 2);
    for c in value.encode_utf16() {
        let value_byte = c as u32;
        if value_byte > 0xff {
            return Err(invalid_query(
                "BYTES literals may contain only bytes, not Unicode characters",
            ));
        }
        hex.push(char::from_digit(value_byte >> 4, 16).expect("hex digit"));
        hex.push(char::from_digit(value_byte & 0xf, 16).expect("hex digit"));
    }
    Ok(hex)
}

impl<'a> Translator<'a> {
    pub(crate) fn render_call(
        &mut self,
        name: &str,
        original: &str,
        open: i32,
        close: i32,
    ) -> Res<Option<String>> {
        match name {
            "CAST" | "SAFE_CAST" => {
                return self
                    .render_cast(
                        if name == "SAFE_CAST" {
                            "TRY_CAST"
                        } else {
                            "CAST"
                        },
                        open,
                        close,
                    )
                    .map(Some);
            }
            "EXTRACT" => return self.render_extract(open, close).map(Some),
            "STRUCT" => return self.render_struct(open, close).map(Some),
            "ARRAY_AGG" => return self.render_array_agg(original, open, close),
            "ARRAY_CONCAT_AGG" => return self.render_array_concat_agg(open, close).map(Some),
            "COUNTIF" => return self.render_count_if(open, close).map(Some),
            "ANY_VALUE" => return self.render_any_value_having(open, close),
            _ => {}
        }
        let a = self.arguments(open, close)?;
        let rendered = match name {
            "SAFE_DIVIDE" => args(
                &a,
                2,
                name,
                &format!(
                    "(CASE WHEN ({}) = 0 THEN NULL ELSE ({}) / ({}) END)",
                    at(&a, 1)?,
                    at(&a, 0)?,
                    at(&a, 1)?
                ),
            )?,
            "IEEE_DIVIDE" => args(
                &a,
                2,
                name,
                &format!("(CAST({} AS DOUBLE) / ({}))", at(&a, 0)?, at(&a, 1)?),
            )?,
            "DIV" => args(
                &a,
                2,
                name,
                &format!("(({}) // ({}))", at(&a, 0)?, at(&a, 1)?),
            )?,
            "IF" => args(
                &a,
                3,
                name,
                &format!(
                    "(CASE WHEN {} THEN {} ELSE {} END)",
                    at(&a, 0)?,
                    at(&a, 1)?,
                    at(&a, 2)?
                ),
            )?,
            "CONCAT" => {
                let ranges = self.argument_ranges(open, close);
                self.render_concat(&a, &ranges)?
            }
            "LOGICAL_AND" => format!("bool_and({})", a.join(", ")),
            "LOGICAL_OR" => format!("bool_or({})", a.join(", ")),
            "ARRAY_LENGTH" => format!("len({})", a.join(", ")),
            "ARRAY_REVERSE" => format!("list_reverse({})", a.join(", ")),
            "ARRAY_SLICE" => args(
                &a,
                3,
                name,
                &format!(
                    "array_slice({}, {}, {})",
                    at(&a, 0)?,
                    slice_offset(&at(&a, 1)?),
                    slice_offset(&at(&a, 2)?)
                ),
            )?,
            "APPROX_QUANTILES" => render_approx_quantiles(&a, name)?,
            "CONTAINS_SUBSTR" => {
                self.needs_unicode_case_fold = true;
                args(
                    &a,
                    2,
                    name,
                    &format!(
                        "contains(_floci_nfkc_casefold({}), _floci_nfkc_casefold({}))",
                        at(&a, 0)?,
                        at(&a, 1)?
                    ),
                )?
            }
            "BYTE_LENGTH" => {
                exact_args_3(&a, 1, name)?;
                format!("floci_byte_length({})", at(&a, 0)?)
            }
            "TO_HEX" => args(&a, 1, name, &format!("lower(hex({}))", at(&a, 0)?))?,
            "MD5" => args(&a, 1, name, &format!("from_hex(md5({}))", at(&a, 0)?))?,
            "SHA1" => args(&a, 1, name, &format!("from_hex(sha1({}))", at(&a, 0)?))?,
            "SHA256" => args(&a, 1, name, &format!("from_hex(sha256({}))", at(&a, 0)?))?,
            "LENGTH" => {
                exact_args_3(&a, 1, name)?;
                format!("floci_length({})", at(&a, 0)?)
            }
            "RAND" => args(&a, 0, name, "random()")?,
            "FARM_FINGERPRINT" => {
                exact_args_3(&a, 1, name)?;
                format!("farm_fingerprint({})", at(&a, 0)?)
            }
            "GENERATE_ARRAY" => format!("generate_series({})", a.join(", ")),
            "GENERATE_DATE_ARRAY" => generate_date_array(&a)?,
            "GENERATE_TIMESTAMP_ARRAY" => generate_timestamp_array(&a)?,
            "SPLIT" => {
                if a.len() == 1 {
                    format!("string_split({}, ',')", a[0])
                } else {
                    format!("string_split({})", a.join(", "))
                }
            }
            "FORMAT" => format!("printf({})", a.join(", ")),
            "INITCAP" => self.initcap(&a)?,
            "TO_JSON_STRING" => render_to_json_string(&a, name)?,
            "JSON_VALUE" | "JSON_EXTRACT_SCALAR" => {
                if a.len() == 1 {
                    format!("json_extract_string({}, '$')", a[0])
                } else {
                    format!("json_extract_string({})", a.join(", "))
                }
            }
            "JSON_QUERY" | "JSON_EXTRACT" => {
                if a.len() == 1 {
                    format!("json_extract({}, '$')", a[0])
                } else {
                    format!("json_extract({})", a.join(", "))
                }
            }
            "JSON_TYPE" => args(
                &a,
                1,
                name,
                &format!(
                    "(CASE json_type({})\
                     \x20WHEN 'OBJECT' THEN 'object' WHEN 'ARRAY' THEN 'array' WHEN 'VARCHAR' THEN 'string'\
                     \x20WHEN 'BOOLEAN' THEN 'boolean' WHEN 'NULL' THEN 'null'\
                     \x20WHEN 'BIGINT' THEN 'number' WHEN 'UBIGINT' THEN 'number' WHEN 'HUGEINT' THEN 'number'\
                     \x20WHEN 'DOUBLE' THEN 'number' END)",
                    at(&a, 0)?
                ),
            )?,
            "REGEXP_CONTAINS" => format!("regexp_matches({})", a.join(", ")),
            "REGEXP_EXTRACT" => {
                let rendered = self.regexp_extract("regexp_extract", &a, open, close)?;
                args(&a, 2, name, &rendered)?
            }
            "REGEXP_EXTRACT_ALL" => {
                let rendered = self.regexp_extract("regexp_extract_all", &a, open, close)?;
                args(&a, 2, name, &rendered)?
            }
            "REGEXP_REPLACE" => args(
                &a,
                3,
                name,
                &format!(
                    "regexp_replace({}, {}, {}, 'g')",
                    at(&a, 0)?,
                    at(&a, 1)?,
                    at(&a, 2)?
                ),
            )?,
            "CURRENT_TIMESTAMP" => "current_timestamp".to_string(),
            "CURRENT_DATE" => "current_date".to_string(),
            "CURRENT_DATETIME" => "CAST(current_timestamp AS TIMESTAMP)".to_string(),
            "GENERATE_UUID" => "CAST(uuid() AS VARCHAR)".to_string(),
            "APPROX_COUNT_DISTINCT" => {
                args(&a, 1, name, &format!("COUNT(DISTINCT {})", at(&a, 0)?))?
            }
            "UNIX_SECONDS" => format!(
                "list_extract(list_transform([(CAST({} AS TIMESTAMPTZ))], _floci_unix_seconds_value -> \
                 ((epoch_us(_floci_unix_seconds_value) - (epoch_us(_floci_unix_seconds_value) % 1000000 + 1000000) % 1000000) // 1000000)), 1)",
                at(&a, 0)?
            ),
            "UNIX_MILLIS" => format!("epoch_ms(CAST({} AS TIMESTAMPTZ))", at(&a, 0)?),
            "UNIX_MICROS" => format!("epoch_us(CAST({} AS TIMESTAMPTZ))", at(&a, 0)?),
            "UNIX_DATE" => format!("date_diff('day', DATE '1970-01-01', {})", at(&a, 0)?),
            "TIMESTAMP_SECONDS" => {
                format!("make_timestamptz(CAST({} AS BIGINT) * 1000000)", at(&a, 0)?)
            }
            "TIMESTAMP_MILLIS" => {
                format!("make_timestamptz(CAST({} AS BIGINT) * 1000)", at(&a, 0)?)
            }
            "TIMESTAMP_MICROS" => format!("make_timestamptz(CAST({} AS BIGINT))", at(&a, 0)?),
            "TIMESTAMP_ADD" => args(
                &a,
                2,
                name,
                &format!(
                    "({} + {})",
                    timestamp_arithmetic_value(&temporal_operand(&at(&a, 0)?, name)),
                    at(&a, 1)?
                ),
            )?,
            "TIMESTAMP_SUB" => args(
                &a,
                2,
                name,
                &format!(
                    "({} - {})",
                    timestamp_arithmetic_value(&temporal_operand(&at(&a, 0)?, name)),
                    at(&a, 1)?
                ),
            )?,
            "DATETIME_ADD" | "TIME_ADD" => args(
                &a,
                2,
                name,
                &format!("({} + {})", temporal_operand(&at(&a, 0)?, name), at(&a, 1)?),
            )?,
            "DATETIME_SUB" | "TIME_SUB" => args(
                &a,
                2,
                name,
                &format!("({} - {})", temporal_operand(&at(&a, 0)?, name), at(&a, 1)?),
            )?,
            "DATE_ADD" => args(
                &a,
                2,
                name,
                &format!(
                    "CAST({} + {} AS DATE)",
                    temporal_operand(&at(&a, 0)?, name),
                    at(&a, 1)?
                ),
            )?,
            "DATE_SUB" => args(
                &a,
                2,
                name,
                &format!(
                    "CAST({} - {} AS DATE)",
                    temporal_operand(&at(&a, 0)?, name),
                    at(&a, 1)?
                ),
            )?,
            "TIMESTAMP_DIFF" | "DATETIME_DIFF" | "DATE_DIFF" | "TIME_DIFF" => args(
                &a,
                3,
                name,
                &date_diff(
                    &temporal_operand(&at(&a, 0)?, name),
                    &temporal_operand(&at(&a, 1)?, name),
                    &at(&a, 2)?,
                ),
            )?,
            "TIMESTAMP_TRUNC" => render_timestamp_trunc(&a, name)?,
            "DATETIME_TRUNC" => exact_args_4(
                &a,
                2,
                name,
                &date_trunc(
                    &temporal_operand(&at(&a, 0)?, name),
                    &at(&a, 1)?,
                    false,
                    Some("TIMESTAMP"),
                ),
            )?,
            "DATE_TRUNC" => render_date_trunc(&a, name)?,
            "LAST_DAY" => render_last_day(&a, name)?,
            "FORMAT_TIMESTAMP" | "FORMAT_DATETIME" | "FORMAT_DATE" | "FORMAT_TIME" => {
                let value = if name == "FORMAT_TIME" {
                    format!("(DATE '1970-01-01' + {})", format_value(&at(&a, 1)?, name))
                } else {
                    format_value(&at(&a, 1)?, name)
                };
                let rendered = format_call(name, &value, &at(&a, 0)?);
                args(&a, 2, name, &rendered)?
            }
            "PARSE_TIMESTAMP" => render_parse_timestamp(&a, name, false)?,
            "PARSE_DATETIME" => args(
                &a,
                2,
                name,
                &format!("strptime({}, {})", at(&a, 1)?, time_format(&at(&a, 0)?)),
            )?,
            "PARSE_DATE" => args(
                &a,
                2,
                name,
                &format!(
                    "CAST(strptime({}, {}) AS DATE)",
                    at(&a, 1)?,
                    time_format(&at(&a, 0)?)
                ),
            )?,
            "DATE" => {
                if a.len() == 3 {
                    format!("make_date({})", a.join(", "))
                } else {
                    format!("CAST({} AS DATE)", at(&a, 0)?)
                }
            }
            "DATETIME" => format!("CAST({} AS TIMESTAMP)", at(&a, 0)?),
            "TIMESTAMP" => format!("CAST({} AS TIMESTAMPTZ)", at(&a, 0)?),
            _ => format!("{original}({})", a.join(", ")),
        };
        Ok(Some(rendered))
    }
}

pub(crate) fn generate_date_array(a: &[String]) -> Res<String> {
    if a.len() < 2 || a.len() > 3 {
        return Err(invalid_query(format!(
            "No matching signature for function GENERATE_DATE_ARRAY with {} arguments",
            a.len()
        )));
    }
    let step = if a.len() == 3 {
        a[2].as_str()
    } else {
        "INTERVAL 1 DAY"
    };
    Ok(format!(
        "(CASE WHEN ({step}) = INTERVAL 0 DAY THEN error('GENERATE_ARRAY step cannot be 0.') \
         ELSE CAST(generate_series(CAST(CAST({} AS DATE) AS TIMESTAMP), \
         CAST(CAST({} AS DATE) AS TIMESTAMP), {step}) AS DATE[]) END)",
        a[0], a[1]
    ))
}

pub(crate) fn generate_timestamp_array(a: &[String]) -> Res<String> {
    if a.len() != 3 {
        return Err(invalid_query(format!(
            "No matching signature for function GENERATE_TIMESTAMP_ARRAY with {} arguments",
            a.len()
        )));
    }
    let step = &a[2];
    Ok(format!(
        "(CASE WHEN ({step}) = INTERVAL 0 DAY THEN error('GENERATE_ARRAY step cannot be 0.') \
         ELSE CAST(generate_series(CAST({} AS TIMESTAMPTZ), CAST({} AS TIMESTAMPTZ), {step}) AS TIMESTAMPTZ[]) END)",
        a[0], a[1]
    ))
}

impl<'a> Translator<'a> {
    pub(crate) fn render_count_if(&mut self, open: i32, close: i32) -> Res<String> {
        let ranges = self.argument_ranges(open, close);
        if ranges.len() != 1 {
            let a = self.arguments(open, close)?;
            return args(&a, 1, "COUNTIF", "");
        }
        let first = self.next_significant(open + 1, close);
        let distinct = first >= 0 && self.tokens[first as usize].is_keyword("DISTINCT");
        let rendered = self.render(if distinct { first + 1 } else { open + 1 }, close)?;
        let condition = jtrim(&rendered);
        Ok(format!(
            "count({}CASE WHEN {condition} THEN 1 END)",
            if distinct { "DISTINCT " } else { "" }
        ))
    }

    pub(crate) fn render_concat(
        &mut self,
        arguments: &[String],
        ranges: &[Vec<i32>],
    ) -> Res<String> {
        if arguments.is_empty() {
            return Err(invalid_query("CONCAT requires at least one argument"));
        }
        let mut bytes = false;
        for range in ranges {
            if self.is_bytes_expression(range[0], range[1])? {
                bytes = true;
                break;
            }
        }
        if bytes {
            let parts: Vec<String> = arguments
                .iter()
                .map(|argument| format!("({argument})"))
                .collect();
            return Ok(format!("({})", parts.join(" || ")));
        }
        let call = self.generated_concat_alias;
        self.generated_concat_alias += 1;
        let value = format!("_floci_concat_value_{call}");
        let mut fields = Vec::with_capacity(arguments.len());
        let mut values = Vec::with_capacity(arguments.len());
        for i in 0..arguments.len() {
            let field = quote_ident(&format!("_floci_concat_{call}_{i}"));
            values.push(format!("{value}.{field}"));
            fields.push(field);
        }
        let mut packed = Vec::with_capacity(arguments.len());
        for i in 0..arguments.len() {
            packed.push(format!("{} := {}", fields[i], arguments[i]));
        }
        let nulls: Vec<String> = values
            .iter()
            .map(|item| format!("{item} IS NULL"))
            .collect();
        Ok(format!(
            "list_extract(list_transform([struct_pack({})], {value} -> CASE WHEN {} THEN NULL ELSE concat({}) END), 1)",
            packed.join(", "),
            nulls.join(" OR "),
            values.join(", ")
        ))
    }
}

pub(crate) const BYTES_FUNCTIONS: [&str; 8] = [
    "FROM_HEX",
    "FROM_BASE64",
    "FROM_BASE32",
    "MD5",
    "SHA1",
    "SHA256",
    "SHA512",
    "CODE_POINTS_TO_BYTES",
];

impl<'a> Translator<'a> {
    pub(crate) fn is_bytes_expression(&mut self, start: i32, end: i32) -> Res<bool> {
        let item = self.significant_2(start, end);
        if item.is_empty() {
            return Ok(false);
        }
        if item.len() == 1 {
            return Ok(item[0].kind == Kind::Bytes);
        }
        let mut first = start;
        while matches!(self.tokens[first as usize].kind, Kind::Space | Kind::Raw) {
            first += 1;
        }
        let open = self.next_significant(first + 1, end);
        if self.tokens[first as usize].kind != Kind::Ident
            || open < 0
            || !self.tokens[open as usize].is_punct("(")
        {
            return Ok(false);
        }
        let close = self.matching_paren(open)?;
        if self.next_significant(close + 1, end) >= 0 {
            return Ok(false);
        }
        let name = self.tokens[first as usize].upper();
        if BYTES_FUNCTIONS.contains(&name.as_str()) {
            return Ok(true);
        }
        if name == "CAST" || name == "SAFE_CAST" {
            let close = self.matching_paren(open)?;
            let r#as = self.top_level_as(open + 1, close);
            let r#type = if r#as < 0 {
                -1
            } else {
                let close = self.matching_paren(open)?;
                self.next_significant(r#as + 1, close)
            };
            return Ok(r#type >= 0 && self.tokens[r#type as usize].is_keyword("BYTES"));
        }
        Ok(false)
    }

    pub(crate) fn render_array_concat_agg(&mut self, open: i32, close: i32) -> Res<String> {
        let mut limit = -1;
        let mut depth = 0;
        for k in (open + 1)..close {
            let token = self.tokens[k as usize].clone();
            if token.is_punct("(") || token.is_punct("[") {
                depth += 1;
            } else if token.is_punct(")") || token.is_punct("]") {
                depth -= 1;
            } else if depth == 0 && !self.is_preceded_by_dot(k) && token.is_keyword("LIMIT") {
                limit = k;
            }
        }
        let body_end = if limit >= 0 { limit } else { close };
        let mut arrays = format!("list({})", jtrim(&self.render(open + 1, body_end)?));
        arrays = format!(
            "list_filter({arrays}, _floci_concat_array -> _floci_concat_array IS NOT NULL)"
        );
        let mut concatenated = "_floci_concat_arrays".to_string();
        if limit >= 0 {
            concatenated = format!(
                "list_slice({concatenated}, 1, {})",
                self.array_agg_limit(limit, close)?
            );
        }
        Ok(format!(
            "list_extract(list_transform([{arrays}], _floci_concat_arrays -> CASE WHEN \
             coalesce(len(_floci_concat_arrays), 0) = 0 THEN NULL ELSE flatten({concatenated}) END), 1)"
        ))
    }
}

pub(crate) fn render_to_json_string(arguments: &[String], name: &str) -> Res<String> {
    ranged_args(arguments, 1, 2, name)?;
    Ok(format!("floci_to_json_string({})", arguments.join(", ")))
}

static RESPECT_NULLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)^(?:.*[ \t\n\x0B\f\r]+RESPECT[ \t\n\x0B\f\r]+NULLS[ \t\n\x0B\f\r]*)$")
        .expect("valid regex")
});
static NULLS_MODIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[ \t\n\x0B\f\r]+(?:IGNORE|RESPECT)[ \t\n\x0B\f\r]+NULLS[ \t\n\x0B\f\r]*$")
        .expect("valid regex")
});
static LEADING_DISTINCT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^DISTINCT[ \t\n\x0B\f\r]+").expect("valid regex"));

pub(crate) fn render_approx_quantiles(arguments: &[String], name: &str) -> Res<String> {
    if arguments.len() != 2 {
        return args(arguments, 2, name, "");
    }
    let count_argument = &arguments[1];
    let respect_nulls = RESPECT_NULLS.is_match(count_argument);
    let quantile_count = jtrim(&NULLS_MODIFIER.replacen(count_argument, 1, "")).to_string();
    if respect_nulls {
        let value = at(arguments, 0)?;
        let expression = jtrim(&LEADING_DISTINCT.replacen(&value, 1, "")).to_string();
        let values = format!("list({value} ORDER BY {expression} ASC NULLS FIRST)");
        let index = format!(
            "CAST(floor(CAST(_floci_quantile_index AS DOUBLE) * (len(_floci_quantile_values) - 1) / CAST({quantile_count} AS DOUBLE)) AS BIGINT) + 1"
        );
        return Ok(format!(
            "list_extract(list_transform([{values}], _floci_quantile_values -> CASE WHEN len(\
             list_filter(_floci_quantile_values, _floci_quantile_value -> _floci_quantile_value IS NOT NULL)) \
             = 0 THEN NULL ELSE list_transform(generate_series(0, CAST({quantile_count} AS BIGINT)), \
             _floci_quantile_index -> list_extract(_floci_quantile_values, {index})) END), 1)"
        ));
    }
    Ok(format!(
        "quantile_disc({}, list_transform(generate_series(0, CAST({quantile_count} AS BIGINT)), x -> CAST(x AS DOUBLE) / CAST({quantile_count} AS DOUBLE)))",
        at(arguments, 0)?
    ))
}

impl<'a> Translator<'a> {
    pub(crate) fn render_hll_count(
        &mut self,
        function: &str,
        open: i32,
        close: i32,
    ) -> Res<Option<String>> {
        let arguments = self.arguments(open, close)?;
        Ok(match function {
            "INIT" => {
                hll_args(&arguments, 1, 2, function)?;
                let precision = if arguments.len() == 2 {
                    format!(", CAST({} AS INTEGER)", at(&arguments, 1)?)
                } else {
                    String::new()
                };
                Some(format!("floci_hll_init({}{precision})", at(&arguments, 0)?))
            }
            "EXTRACT" => {
                hll_args(&arguments, 1, 1, function)?;
                Some(format!(
                    "floci_hll_extract(CAST({} AS BLOB))",
                    at(&arguments, 0)?
                ))
            }
            "MERGE" => {
                hll_args(&arguments, 1, 1, function)?;
                Some(format!(
                    "floci_hll_merge(CAST({} AS BLOB))",
                    at(&arguments, 0)?
                ))
            }
            "MERGE_PARTIAL" => {
                hll_args(&arguments, 1, 1, function)?;
                Some(format!(
                    "floci_hll_merge_partial(CAST({} AS BLOB))",
                    at(&arguments, 0)?
                ))
            }
            _ => None,
        })
    }

    pub(crate) fn render_safe_call(
        &mut self,
        function: &str,
        open: i32,
        close: i32,
    ) -> Res<Option<String>> {
        let a = self.arguments(open, close)?;
        Ok(match function {
            "PARSE_DATE" => Some(args(
                &a,
                2,
                "SAFE.PARSE_DATE",
                &format!(
                    "CAST(try_strptime({}, {}) AS DATE)",
                    at(&a, 1)?,
                    time_format(&at(&a, 0)?)
                ),
            )?),
            "PARSE_TIMESTAMP" => Some(render_parse_timestamp(&a, "SAFE.PARSE_TIMESTAMP", true)?),
            "FROM_HEX" => Some(render_safe_from_hex(&a)?),
            _ => None,
        })
    }
}

pub(crate) fn render_safe_from_hex(arguments: &[String]) -> Res<String> {
    exact_args_4(arguments, 1, "SAFE.FROM_HEX", "")?;
    Ok(format!(
        "list_extract(list_transform([coalesce({}, CAST(NULL AS VARCHAR))], _floci_hex_value -> CASE WHEN \
         regexp_full_match(_floci_hex_value, '[0-9A-Fa-f]*') THEN from_hex(_floci_hex_value) END), 1)",
        at(arguments, 0)?
    ))
}

pub(crate) fn render_parse_timestamp(arguments: &[String], name: &str, safe: bool) -> Res<String> {
    if arguments.len() < 2 || arguments.len() > 3 {
        return Err(invalid_query(format!(
            "No matching signature for function {name} with {} arguments",
            arguments.len()
        )));
    }
    let parser = if safe { "try_strptime" } else { "strptime" };
    let parsed = format!(
        "{parser}({}, {})",
        at(arguments, 1)?,
        time_format(&at(arguments, 0)?)
    );
    let zone = if arguments.len() == 3 {
        at(arguments, 2)?
    } else {
        quote_literal("UTC")
    };
    Ok(format!(
        "list_extract(list_transform([{parsed}], _floci_parsed_timestamp -> CASE WHEN \
         typeof(_floci_parsed_timestamp) = 'TIMESTAMP WITH TIME ZONE' \
         THEN CAST(_floci_parsed_timestamp AS TIMESTAMPTZ) ELSE timezone(\
         {zone}, CAST(_floci_parsed_timestamp AS TIMESTAMP)) END), 1)"
    ))
}

pub(crate) const INITCAP_DELIMITERS: &str = r#"(' ' || chr(9) || chr(10) || chr(11) || chr(12) || chr(13) || '[](){}/|\<>!?@"^#$&~_,.:;*%+-')"#;

impl<'a> Translator<'a> {
    pub(crate) fn initcap(&mut self, a: &[String]) -> Res<String> {
        if a.is_empty() || a.len() > 2 {
            return Err(invalid_query(format!(
                "No matching signature for function INITCAP with {} arguments",
                a.len()
            )));
        }
        let d = if a.len() == 2 {
            format!("({})", a[1])
        } else {
            INITCAP_DELIMITERS.to_string()
        };
        let v = format!("_floci_initcap_{}", self.generated_initcap_name);
        self.generated_initcap_name += 1;
        let i = format!("{v}_i");
        let s = format!("{v}.s");
        let ch = format!("substr({s}, {i}, 1)");
        Ok(format!(
            "list_extract(list_transform([struct_pack(s := ({}), d := {d})], {v} -> CASE WHEN {s} IS NULL OR {v}.d IS NULL THEN NULL ELSE array_to_string(list_transform(\
             range(1, length({s}) + 1), {i} -> CASE WHEN strpos({v}.d, {ch}) > 0 THEN \
             {ch} WHEN {i} = 1 OR strpos({v}.d, substr({s}, {i} - 1, 1)) > 0 THEN upper(\
             {ch}) ELSE lower({ch}) END), '') END), 1)",
            a[0]
        ))
    }

    pub(crate) fn render_net(
        &mut self,
        function: &str,
        open: i32,
        close: i32,
    ) -> Res<Option<String>> {
        let arguments = self.arguments(open, close)?;
        Ok(match function {
            "SAFE_IP_FROM_STRING" => {
                exact_args_3(&arguments, 1, "NET.SAFE_IP_FROM_STRING")?;
                Some(format!("safe_ip_from_string({})", at(&arguments, 0)?))
            }
            "IP_FROM_STRING" => {
                exact_args_3(&arguments, 1, "NET.IP_FROM_STRING")?;
                Some(format!("ip_from_string({})", at(&arguments, 0)?))
            }
            "IP_TO_STRING" => {
                exact_args_3(&arguments, 1, "NET.IP_TO_STRING")?;
                Some(format!("ip_to_string({})", at(&arguments, 0)?))
            }
            "IP_TRUNC" => {
                exact_args_3(&arguments, 2, "NET.IP_TRUNC")?;
                Some(format!(
                    "ip_trunc({}, {})",
                    at(&arguments, 0)?,
                    at(&arguments, 1)?
                ))
            }
            _ => None,
        })
    }
}

pub(crate) fn hll_args(
    arguments: &[String],
    minimum: i32,
    maximum: i32,
    function: &str,
) -> Res<()> {
    if (arguments.len() as i32) < minimum || arguments.len() as i32 > maximum {
        return Err(invalid_query(format!(
            "No matching signature for function HLL_COUNT.{function} with {} arguments",
            arguments.len()
        )));
    }
    Ok(())
}

pub(crate) fn args(a: &[String], expected: i32, name: &str, rendered: &str) -> Res<String> {
    if (a.len() as i32) < expected {
        return Err(invalid_query(format!(
            "No matching signature for function {name} with {} arguments",
            a.len()
        )));
    }
    Ok(rendered.to_string())
}

pub(crate) fn exact_args_4(
    arguments: &[String],
    expected: i32,
    name: &str,
    rendered: &str,
) -> Res<String> {
    if arguments.len() as i32 != expected {
        return Err(invalid_query(format!(
            "No matching signature for function {name} with {} arguments",
            arguments.len()
        )));
    }
    Ok(rendered.to_string())
}

pub(crate) fn exact_args_3(arguments: &[String], expected: i32, name: &str) -> Res<()> {
    ranged_args(arguments, expected, expected, name)
}

pub(crate) fn ranged_args(arguments: &[String], minimum: i32, maximum: i32, name: &str) -> Res<()> {
    if (arguments.len() as i32) < minimum || arguments.len() as i32 > maximum {
        return Err(invalid_query(format!(
            "No matching signature for function {name} with {} arguments",
            arguments.len()
        )));
    }
    Ok(())
}

pub(crate) fn at(a: &[String], index: i32) -> Res<String> {
    if index as usize >= a.len() {
        return Err(invalid_query(format!(
            "Missing function argument {}",
            index + 1
        )));
    }
    Ok(jtrim(&a[index as usize]).to_string())
}

pub(crate) const SHARED_ELEMENTS: &str = "AaBbdHhIjMmpSTUuVWwXyZ";

pub(crate) const COMPOSITE_ELEMENTS: [(&str, &str); 6] = [
    ("%F", "%Y-%m-%d"),
    ("%D", "%m/%d/%y"),
    ("%x", "%m/%d/%y"),
    ("%R", "%H:%M"),
    ("%r", "%I:%M:%S %p"),
    ("%E4Y", "%Y"),
];

fn composite_element(element: &str) -> Option<&'static str> {
    COMPOSITE_ELEMENTS
        .iter()
        .find(|(key, _)| *key == element)
        .map(|(_, value)| *value)
}

pub(crate) const EMULATED_ELEMENTS: [&str; 14] = [
    "%C", "%F", "%G", "%Y", "%c", "%e", "%g", "%J", "%k", "%l", "%P", "%Q", "%s", "%E*S",
];

pub(crate) static PER_ROW_ELEMENTS: LazyLock<Vec<String>> = LazyLock::new(per_row_elements);

pub(crate) fn per_row_elements() -> Vec<String> {
    let mut elements: Vec<String> = ["%%", "%t", "%n", "%z", "%Ez"]
        .iter()
        .map(|e| e.to_string())
        .collect();
    for c in SHARED_ELEMENTS.chars() {
        elements.push(format!("%{c}"));
    }
    let composites: std::collections::BTreeSet<&str> =
        COMPOSITE_ELEMENTS.iter().map(|(key, _)| *key).collect();
    elements.extend(composites.into_iter().map(str::to_string));
    elements.extend(EMULATED_ELEMENTS.iter().map(|e| e.to_string()));
    elements
        .into_iter()
        .collect::<IndexSet<String>>()
        .into_iter()
        .collect()
}

pub(crate) fn format_call(function: &str, value: &str, format: &str) -> String {
    let Some(constant) = constant_string(format) else {
        return per_row_format(function, value, format);
    };
    let mut parts = Vec::new();
    let mut pattern = String::new();
    let mut emulated = false;
    for element in format_elements(&constant) {
        let fragment = if printed_as_written(function, &element) {
            Some(element.replace('%', "%%"))
        } else {
            strftime_pattern(&element)
        };
        if let Some(fragment) = fragment {
            pattern.push_str(&fragment);
            continue;
        }
        if !pattern.is_empty() {
            parts.push(strftime_call(FORMAT_VALUE, &pattern));
            pattern.clear();
        }
        parts.push(emulated_element(FORMAT_VALUE, &element));
        emulated = true;
    }
    if !emulated {
        return strftime_call(value, &pattern);
    }
    if !pattern.is_empty() {
        parts.push(strftime_call(FORMAT_VALUE, &pattern));
    }
    let body = if parts.len() == 1 {
        parts[0].clone()
    } else {
        format!("({})", parts.join(" || "))
    };
    format!("list_extract(list_transform([({value})], {FORMAT_VALUE} -> {body}), 1)")
}

fn printed_as_written_set(function: &str) -> &'static [&'static str] {
    match function {
        "FORMAT_DATE" => &[
            "%c", "%H", "%I", "%k", "%l", "%M", "%P", "%p", "%R", "%r", "%S", "%s", "%T", "%X",
            "%Z", "%z", "%Ez", "%E*S",
        ],
        "FORMAT_DATETIME" => &["%Z", "%z", "%Ez"],
        "FORMAT_TIME" => &[
            "%A", "%a", "%B", "%b", "%C", "%c", "%D", "%d", "%e", "%F", "%G", "%g", "%h", "%J",
            "%j", "%m", "%Q", "%s", "%U", "%u", "%V", "%W", "%w", "%x", "%Y", "%y", "%Z", "%z",
            "%Ez", "%E4Y",
        ],
        _ => &[],
    }
}

static ONE_DIGIT_FRACTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:%E[0-9]S)$").expect("valid regex"));

pub(crate) fn printed_as_written(function: &str, element: &str) -> bool {
    printed_as_written_set(function).contains(&element)
        || function == "FORMAT_DATE" && ONE_DIGIT_FRACTION.is_match(element)
}

pub(crate) const FORMAT_VALUE: &str = "_floci_format_value";
pub(crate) const FORMAT_ROW: &str = "_floci_format_row";
pub(crate) const FORMAT_ELEMENT: &str = "_floci_format_element";

pub(crate) fn per_row_format(function: &str, value: &str, format: &str) -> String {
    let row_value = format!("{FORMAT_ROW}.v");
    let mut elements = format!("CASE {FORMAT_ELEMENT}");
    for element in PER_ROW_ELEMENTS.iter() {
        if printed_as_written(function, element) {
            continue;
        }
        let pattern = strftime_pattern(element);
        elements.push_str(" WHEN ");
        elements.push_str(&quote_literal(element));
        elements.push_str(" THEN ");
        elements.push_str(&match pattern {
            Some(pattern) => strftime_call(&row_value, &pattern),
            None => emulated_element(&row_value, element),
        });
    }
    elements.push_str(" ELSE ");
    elements.push_str(FORMAT_ELEMENT);
    elements.push_str(" END");
    let digits = format!("ltrim(regexp_extract({FORMAT_ELEMENT}, '[0-9]+'), '0')");
    // FORMAT_DATE prints a one-digit %E<n>S as written and renders zero seconds for two or more digits.
    let fraction_pattern = if function == "FORMAT_DATE" {
        "%E[0-9][0-9]+S"
    } else {
        "%E[0-9]+S"
    };
    let fraction = format!(
        "CASE WHEN regexp_full_match({FORMAT_ELEMENT}, '{fraction_pattern}') THEN {} ELSE {elements} END",
        fractional_seconds(
            &row_value,
            &format!(
                "CASE WHEN length({digits}) > 2 THEN {MAX_FRACTION_DIGITS} ELSE least(CAST('0' || {digits} AS INTEGER), {MAX_FRACTION_DIGITS}) END"
            )
        )
    );
    format!(
        "list_extract(list_transform([struct_pack(v := ({value}), f := ({format}))], {FORMAT_ROW} -> CASE WHEN {FORMAT_ROW}.f IS NULL OR {row_value} IS NULL THEN NULL ELSE array_to_string(\
         list_transform(regexp_extract_all({FORMAT_ROW}.f, '%E\\*S|%E[0-9]+S|%E4Y|%Ez|%.?|[^%]+'), \
         {FORMAT_ELEMENT} -> {fraction}), '') END), 1)"
    )
}

pub(crate) fn strftime_call(value: &str, pattern: &str) -> String {
    format!("strftime({value}, {})", quote_literal(pattern))
}

pub(crate) fn format_elements(format: &str) -> Vec<String> {
    let mut elements = Vec::new();
    let length = jlen(format);
    let mut i = 0;
    while i < length {
        let end = if jchar_at(format, i) != '%' {
            let end = jindex_of(format, "%", i);
            if end < 0 { length } else { end }
        } else if i + 1 == length {
            i + 1
        } else if jchar_at(format, i + 1) == 'E' {
            extended_element_end(format, i + 2)
        } else {
            i + 2
        };
        elements.push(jsub(format, i, end));
        i = end;
    }
    elements
}

fn starts_with_at(s: &str, prefix: &str, at: i32) -> bool {
    at >= 0 && at <= jlen(s) && jsub_from(s, at).starts_with(prefix)
}

pub(crate) fn extended_element_end(format: &str, i: i32) -> i32 {
    if starts_with_at(format, "*S", i) || starts_with_at(format, "4Y", i) {
        return i + 2;
    }
    if starts_with_at(format, "z", i) {
        return i + 1;
    }
    let mut digits = i;
    while digits < jlen(format) && is_digit(jchar_at(format, digits)) {
        digits += 1;
    }
    if digits > i && digits < jlen(format) && jchar_at(format, digits) == 'S' {
        digits + 1
    } else {
        i
    }
}

static FRACTION_ELEMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:%E[0-9]+S)$").expect("valid regex"));

pub(crate) fn strftime_pattern(element: &str) -> Option<String> {
    if jchar_at(element, 0) != '%' {
        return Some(element.to_string());
    }
    if let Some(composite) = composite_element(element)
        && !EMULATED_ELEMENTS.contains(&element) {
            return Some(composite.to_string());
        }
    if jlen(element) == 2
        && (jchar_at(element, 1) == '%' || SHARED_ELEMENTS.contains(jchar_at(element, 1)))
    {
        return Some(element.to_string());
    }
    if EMULATED_ELEMENTS.contains(&element) || FRACTION_ELEMENT.is_match(element) {
        return None;
    }
    Some(match element {
        "%t" => "\t".to_string(),
        "%n" => "\n".to_string(),
        // Values are formatted in UTC: FORMAT_TIMESTAMP's time zone argument is not applied.
        "%z" => "+0000".to_string(),
        "%Ez" => "+00:00".to_string(),
        _ => format!("%{element}"),
    })
}

pub(crate) fn emulated_element(value: &str, element: &str) -> String {
    match element {
        "%C" => format!("CAST(year({value}) // 100 AS VARCHAR)"),
        "%Y" => format!("CAST(year({value}) AS VARCHAR)"),
        "%G" => format!("CAST(isoyear({value}) AS VARCHAR)"),
        "%F" => format!("(CAST(year({value}) AS VARCHAR) || strftime({value}, '-%m-%d'))"),
        "%c" => format!(
            "(strftime({value}, '%a %b ') || {} || strftime({value}, ' %H:%M:%S ') || CAST(year({value}) AS VARCHAR))",
            emulated_element(value, "%e")
        ),
        "%e" => format!("lpad(CAST(day({value}) AS VARCHAR), 2, ' ')"),
        "%g" => format!("right(strftime({value}, '%G'), 2)"),
        "%J" => format!(
            "lpad(CAST((weekofyear({value}) - 1) * 7 + isodow({value}) AS VARCHAR), 3, '0')"
        ),
        "%k" => format!("lpad(CAST(hour({value}) AS VARCHAR), 2, ' ')"),
        "%l" => format!("lpad(CAST((hour({value}) + 11) % 12 + 1 AS VARCHAR), 2, ' ')"),
        "%P" => format!("lower(strftime({value}, '%p'))"),
        "%Q" => format!("CAST(quarter({value}) AS VARCHAR)"),
        "%s" => format!(
            "CAST((epoch_us({value}) - (epoch_us({value}) % 1000000 + 1000000) % 1000000) // 1000000 AS VARCHAR)"
        ),
        "%E*S" => format!(
            "(strftime({value}, '%S') || CASE WHEN strftime({value}, '%f') = '000000' \
             THEN '' ELSE '.' || rtrim(strftime({value}, '%f'), '0') END)"
        ),
        _ => {
            let digits = fraction_digits(element);
            if digits == 0 {
                strftime_call(value, "%S")
            } else {
                format!(
                    "(strftime({value}, '%S.') || left(rpad(strftime({value}, '%f'), {digits}, '0'), {digits}))"
                )
            }
        }
    }
}

pub(crate) const MAX_FRACTION_DIGITS: i32 = 18;

pub(crate) fn fraction_digits(element: &str) -> i32 {
    let digits = jsub(element, 2, jlen(element) - 1);
    let digits = digits.trim_start_matches('0');
    if jlen(digits) > 2 {
        MAX_FRACTION_DIGITS
    } else {
        let parsed = if digits.is_empty() {
            0
        } else {
            digits.parse::<i32>().expect("NumberFormatException")
        };
        parsed.min(MAX_FRACTION_DIGITS)
    }
}

pub(crate) fn fractional_seconds(value: &str, digits: &str) -> String {
    format!(
        "list_extract(list_transform([{digits}], _floci_format_digits -> CASE WHEN _floci_format_digits = 0 \
         THEN strftime({value}, '%S') ELSE strftime({value}, '%S.') || left(rpad(strftime({value}, \
         '%f'), _floci_format_digits, '0'), _floci_format_digits) END), 1)"
    )
}

pub(crate) fn time_format(format: &str) -> String {
    let Some(constant) = constant_string(format) else {
        return format.to_string();
    };
    let mut out = String::with_capacity(constant.len() + 16);
    for element in format_elements(&constant) {
        match composite_element(&element) {
            Some(composite) => out.push_str(composite),
            None => out.push_str(&element),
        }
    }
    quote_literal(&out)
}

pub(crate) fn constant_string(sql: &str) -> Option<String> {
    let literal = if sql.starts_with("CAST(") && sql.ends_with(" AS VARCHAR)") {
        jsub(sql, jlen("CAST("), jlen(sql) - jlen(" AS VARCHAR)"))
    } else {
        sql.to_string()
    };
    if is_string_literal(&literal) {
        Some(jsub(&literal, 1, jlen(&literal) - 1).replace("''", "'"))
    } else {
        None
    }
}

pub(crate) fn temporal_operand(operand: &str, function: &str) -> String {
    let mut literal = jstrip(operand).to_string();
    while wrapped_in_parentheses(&literal) {
        literal = jstrip(&jsub(&literal, 1, jlen(&literal) - 1)).to_string();
    }
    if literal.starts_with("CAST(") && literal.ends_with(" AS VARCHAR)") {
        literal = jsub(
            &literal,
            jlen("CAST("),
            jlen(&literal) - jlen(" AS VARCHAR)"),
        );
    }
    if !is_string_literal(&literal) && !(literal == "NULL" && operand.contains(" AS VARCHAR)")) {
        return operand.to_string();
    }
    let r#type = if function.starts_with("DATE_") {
        "DATE"
    } else if function.starts_with("DATETIME_") {
        "TIMESTAMP"
    } else if function.starts_with("TIMESTAMP_") {
        "TIMESTAMPTZ"
    } else {
        "TIME"
    };
    format!("CAST({literal} AS {})", r#type)
}

pub(crate) fn format_value(value: &str, function: &str) -> String {
    let r#type = jsub_from(function, jlen("FORMAT_"));
    let mut bare = jstrip(value).to_string();
    while wrapped_in_parentheses(&bare) {
        bare = jstrip(&jsub(&bare, 1, jlen(&bare) - 1)).to_string();
    }
    if equals_ignore_case(&bare, "NULL") {
        let duck_type = match r#type.as_str() {
            "DATETIME" => "TIMESTAMP",
            "TIMESTAMP" => "TIMESTAMPTZ",
            other => other,
        };
        return format!("CAST(NULL AS {duck_type})");
    }
    temporal_operand(value, &format!("{}_", r#type))
}

pub(crate) fn wrapped_in_parentheses(sql: &str) -> bool {
    let chars: Vec<char> = sql.chars().collect();
    if chars.len() < 2 || chars[0] != '(' || chars[chars.len() - 1] != ')' {
        return false;
    }
    let mut depth = 0;
    let mut quoted = false;
    for (i, &c) in chars.iter().enumerate() {
        if c == '\'' {
            quoted = !quoted;
        } else if !quoted && c == '(' {
            depth += 1;
        } else if !quoted && c == ')' {
            depth -= 1;
            if depth == 0 && i < chars.len() - 1 {
                return false;
            }
        }
    }
    depth == 0
}

pub(crate) fn is_string_literal(sql: &str) -> bool {
    let chars: Vec<char> = sql.chars().collect();
    if chars.len() < 2 || chars[0] != '\'' || chars[chars.len() - 1] != '\'' {
        return false;
    }
    let mut i = 1;
    while i < chars.len() - 1 {
        if chars[i] == '\'' {
            if chars[i + 1] != '\'' || i + 1 == chars.len() - 1 {
                return false;
            }
            i += 1;
        }
        i += 1;
    }
    true
}

pub(crate) fn render_last_day(a: &[String], name: &str) -> Res<String> {
    ranged_args(a, 1, 2, name)?;
    let date = format!("CAST({} AS DATE)", temporal_operand(&at(a, 0)?, name));
    let part = if a.len() == 1 {
        "month".to_string()
    } else {
        jtrim(&at(a, 1)?).to_lowercase()
    };
    match part.as_str() {
        "month" => Ok(format!("last_day({date})")),
        "quarter" | "year" => Ok(format!(
            "CAST(date_trunc('{part}', {date}) + INTERVAL 1 {part} - INTERVAL 1 DAY AS DATE)"
        )),
        "isoweek" => Ok(format!(
            "CAST(date_trunc('week', {date}) + INTERVAL 6 DAY AS DATE)"
        )),
        "week" => Ok(format!("({date} + CAST(6 - dayofweek({date}) AS INTEGER))")),
        _ => Err(invalid_query(format!(
            "LAST_DAY does not support the {} date part",
            jtrim(&at(a, 1)?)
        ))),
    }
}

pub(crate) fn date_part(part: &str) -> String {
    let p = jtrim(part).to_lowercase();
    match p.as_str() {
        "dayofweek" => "dow".to_string(),
        "dayofyear" => "doy".to_string(),
        "isoweek" => "week".to_string(),
        _ => p,
    }
}

static WHITESPACE_RUN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[ \t\n\x0B\f\r]+").expect("valid regex"));

pub(crate) fn week_start_offset(part: &str) -> Option<i32> {
    let normalized = WHITESPACE_RUN.replace_all(jtrim(part), "").to_uppercase();
    if normalized == "WEEK" {
        return Some(6);
    }
    if !normalized.starts_with("WEEK(") || !normalized.ends_with(')') {
        return None;
    }
    match jsub(&normalized, jlen("WEEK("), jlen(&normalized) - 1).as_str() {
        "MONDAY" => Some(0),
        "TUESDAY" => Some(1),
        "WEDNESDAY" => Some(2),
        "THURSDAY" => Some(3),
        "FRIDAY" => Some(4),
        "SATURDAY" => Some(5),
        "SUNDAY" => Some(6),
        _ => None,
    }
}

pub(crate) fn date_diff(end: &str, start: &str, part: &str) -> String {
    let Some(offset) = week_start_offset(part) else {
        return format!(
            "date_diff({}, {start}, {end})",
            quote_literal(&date_part(part))
        );
    };
    let shift = format!(" INTERVAL {offset} DAY");
    format!("date_diff('week', ({start} -{shift}), ({end} -{shift}))")
}

pub(crate) fn date_trunc(
    value: &str,
    part: &str,
    preserve_input_type: bool,
    literal_type: Option<&str>,
) -> String {
    let input = date_trunc_value(value, literal_type);
    let rendered = match week_start_offset(part) {
        None => format!("date_trunc({}, {input})", quote_literal(&date_part(part))),
        Some(offset) => {
            let shift = format!(" INTERVAL {offset} DAY");
            format!("(date_trunc('week', {input} -{shift}) +{shift})")
        }
    };
    if preserve_input_type {
        format!("cast_to_type({rendered}, {input})")
    } else {
        rendered
    }
}

pub(crate) fn render_timestamp_trunc(arguments: &[String], name: &str) -> Res<String> {
    if arguments.len() < 2 || arguments.len() > 3 {
        return Err(invalid_query(format!(
            "No matching signature for function {name} with {} arguments",
            arguments.len()
        )));
    }
    let input = date_trunc_value(
        &temporal_operand(&at(arguments, 0)?, "TIMESTAMP_TRUNC"),
        Some("TIMESTAMPTZ"),
    );
    let zone = if arguments.len() == 3 {
        at(arguments, 2)?
    } else {
        quote_literal("UTC")
    };
    let local = format!("timezone({zone}, {input})");
    let truncated = date_trunc(&local, &at(arguments, 1)?, false, None);
    Ok(format!("timezone({zone}, {truncated})"))
}

pub(crate) fn render_date_trunc(arguments: &[String], name: &str) -> Res<String> {
    if arguments.len() == 2 {
        return Ok(date_trunc(
            &temporal_operand(&at(arguments, 0)?, "DATE_TRUNC"),
            &at(arguments, 1)?,
            true,
            Some("DATE"),
        ));
    }
    render_timestamp_trunc(arguments, name)
}

pub(crate) fn date_trunc_value(value: &str, literal_type: Option<&str>) -> String {
    match literal_type {
        Some(literal_type) if value.starts_with('\'') => format!("CAST({value} AS {literal_type})"),
        _ => value.to_string(),
    }
}

pub(crate) fn timestamp_arithmetic_value(value: &str) -> String {
    if value.starts_with('\'') {
        format!("CAST({value} AS TIMESTAMPTZ)")
    } else {
        value.to_string()
    }
}

impl<'a> Translator<'a> {
    pub(crate) fn regexp_extract(
        &mut self,
        function: &str,
        a: &[String],
        open: i32,
        close: i32,
    ) -> Res<String> {
        if let Some(pattern) = self.single_pattern_text(open, close)? {
            return Ok(format!(
                "{function}({}, {}, {})",
                at(a, 0)?,
                at(a, 1)?,
                if regex_has_capture_group(&pattern) {
                    "1"
                } else {
                    "0"
                }
            ));
        }
        let v = "_floci_regexp.v";
        let p = "_floci_regexp.p";
        Ok(format!(
            "list_extract(list_transform([struct_pack(v := ({}), p := ({}))], _floci_regexp -> CASE WHEN regexp_replace('', concat('|', {p}), 'a\\1') <> '' THEN \
             {function}({v}, {p}, 1) ELSE {function}({v}, {p}, 0) END), 1)",
            at(a, 0)?,
            at(a, 1)?
        ))
    }

    pub(crate) fn single_pattern_text(&mut self, open: i32, close: i32) -> Res<Option<String>> {
        let ranges = self.argument_ranges(open, close);
        if ranges.len() < 2 {
            return Ok(None);
        }
        let pattern = self.significant_2(ranges[1][0], ranges[1][1]);
        if pattern.len() != 1 {
            return Ok(None);
        }
        let t = pattern[0].clone();
        Ok(match t.kind {
            Kind::String => t.value.clone(),
            Kind::NamedParam => {
                let named = self.parameters.named(t.val())?;
                QueryParameters::string_literal_value(Some(&named))
            }
            Kind::PositionalParam => QueryParameters::string_literal_value(t.value.as_deref()),
            _ => None,
        })
    }
}

pub(crate) fn regex_has_capture_group(pattern: &str) -> bool {
    let chars: Vec<char> = pattern.chars().collect();
    let length = chars.len() as i32;
    let at = |i: i32| chars[i as usize];
    let starts = |prefix: &str, i: i32| starts_with_at(pattern, prefix, i);
    let mut p = 0;
    while p < length {
        let c = at(p);
        if c == '\\' && p + 1 < length && at(p + 1) == 'Q' {
            let end = jindex_of(pattern, "\\E", p + 2);
            p = if end < 0 { length } else { end + 1 };
        } else if c == '\\' {
            p += 1;
        } else if c == '[' {
            let mut q = p + 1;
            if q < length && at(q) == '^' {
                q += 1;
            }
            if q < length && at(q) == ']' {
                q += 1;
            }
            while q < length && at(q) != ']' {
                let posix_end = if starts("[:", q) {
                    jindex_of(pattern, ":]", q + 2)
                } else {
                    -1
                };
                if posix_end >= 0 {
                    q = posix_end + 2;
                } else {
                    q += if at(q) == '\\' { 2 } else { 1 };
                }
            }
            p = q;
        } else if c == '('
            && (p + 1 >= length
                || at(p + 1) != '?'
                || starts("(?P<", p)
                || starts("(?<", p) && !starts("(?<=", p) && !starts("(?<!", p))
        {
            return true;
        }
        p += 1;
    }
    false
}

pub(crate) fn slice_offset(offset: &str) -> String {
    format!(
        "list_extract(list_transform([{offset}], _floci_slice_offset -> CASE WHEN _floci_slice_offset >= 0 \
         THEN least(_floci_slice_offset, 9223372036854775806) + 1 ELSE _floci_slice_offset END), 1)"
    )
}

impl<'a> Translator<'a> {
    pub(crate) fn render_cast(&mut self, function: &str, open: i32, close: i32) -> Res<String> {
        let mut depth = 0;
        for k in (open + 1)..close {
            let t = self.tokens[k as usize].clone();
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if depth == 0 && t.is_keyword("AS") {
                let expression = self.significant_2(open + 1, k);
                let expr = jtrim(&self.render(open + 1, k)?).to_string();
                let target_type = self.significant_2(k + 1, close);
                let normalized = split_closing_angles(&target_type);
                let null_literal = expression.len() == 1 && expression[0].is_keyword("NULL");
                if !null_literal && normalized.iter().any(|token| token.is_keyword("STRUCT")) {
                    return self.positional_cast(function, &expr, &normalized, &mut 0, 0);
                }
                let r#type = translate_type(&target_type)?;
                if r#type == "VARCHAR" {
                    if is_float_literal(&expression) {
                        let typed = expression
                            .iter()
                            .any(|token| self.float_literals.contains_key(token));
                        let operand = if typed {
                            expr
                        } else {
                            format!("CAST({expr} AS DOUBLE)")
                        };
                        return Ok(render_string_cast(function, &operand));
                    }
                    if !self.is_definitely_non_float_expression(&expression)? {
                        return Ok(render_string_cast(function, &expr));
                    }
                }
                return Ok(format!("{function}({expr} AS {})", r#type));
            }
        }
        Ok(format!("{function}({})", self.render(open + 1, close)?))
    }
}

pub(crate) fn renders_as_number(duck_type: &str) -> bool {
    duck_type == "DOUBLE" || duck_type == "FLOAT" || duck_type.starts_with("DECIMAL")
}

fn has_float_marker(text: &str) -> bool {
    text.contains(['.', 'e', 'E'])
}

pub(crate) fn is_float_literal(expression: &[Tok]) -> bool {
    if expression.len() == 2 && (expression[0].is_punct("-") || expression[0].is_punct("+")) {
        return is_float_literal(&expression[1..]);
    }
    expression.len() == 1
        && expression[0].kind == Kind::Number
        && has_float_marker(&expression[0].text)
}

const NON_FLOAT_LITERAL_TYPES: [&str; 11] = [
    "DATE",
    "TIME",
    "DATETIME",
    "TIMESTAMP",
    "STRING",
    "BYTES",
    "BOOL",
    "BOOLEAN",
    "INT64",
    "INTEGER",
    "JSON",
];

impl<'a> Translator<'a> {
    pub(crate) fn is_definitely_non_float_expression(&mut self, expression: &[Tok]) -> Res<bool> {
        if expression.is_empty() {
            return Ok(false);
        }
        let first = expression[0].clone();
        if expression.len() == 1 {
            if first.kind == Kind::String || first.kind == Kind::Bytes {
                return Ok(true);
            }
            if first.kind == Kind::Number {
                return Ok(!has_float_marker(&first.text));
            }
            return Ok(false);
        }
        if first.kind == Kind::Ident
            && NON_FLOAT_LITERAL_TYPES.contains(&first.upper().as_str())
            && expression[1].kind == Kind::String
        {
            return Ok(true);
        }
        if (first.is_keyword("CAST") || first.is_keyword("SAFE_CAST"))
            && expression[1].is_punct("(")
        {
            let close = matching_parenthesis(expression, 1);
            let r#as = top_level_token(expression, 2, close, "AS");
            if close == expression.len() as i32 - 1 && r#as >= 0 {
                let cast_type = &expression[(r#as + 1) as usize..close as usize];
                return Ok(cast_type.is_empty() || !renders_as_number(&translate_type(cast_type)?));
            }
        }
        if first.kind == Kind::Ident && expression.len() > 2 && expression[1].is_punct("(") {
            let close = matching_parenthesis(expression, 1);
            if close == expression.len() as i32 - 1 && first.is_keyword("MOD") {
                let mod_arguments = call_arguments(expression, 1, close);
                if mod_arguments.is_empty() {
                    return Ok(false);
                }
                for argument in &mod_arguments {
                    if !self.is_definitely_non_float_expression(argument)? {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
        }
        let mut depth = 0;
        for index in 0..expression.len() {
            let token = &expression[index];
            if token.is_punct("(") {
                depth += 1;
            } else if token.is_punct(")") {
                depth -= 1;
            } else if depth == 0
                && index > 0
                && index < expression.len() - 1
                && (token.is_punct("+") || token.is_punct("-") || token.is_punct("*"))
            {
                return Ok(
                    self.is_definitely_non_float_expression(&expression[..index])?
                        && self.is_definitely_non_float_expression(&expression[index + 1..])?,
                );
            }
        }
        Ok(false)
    }
}

pub(crate) fn call_arguments(expression: &[Tok], open: i32, close: i32) -> Vec<Vec<Tok>> {
    let mut arguments = Vec::new();
    let mut depth = 0;
    let mut start = open + 1;
    for index in (open + 1)..close {
        let token = &expression[index as usize];
        if token.is_punct("(") || token.is_punct("[") {
            depth += 1;
        } else if token.is_punct(")") || token.is_punct("]") {
            depth -= 1;
        } else if depth == 0 && token.is_punct(",") {
            arguments.push(expression[start as usize..index as usize].to_vec());
            start = index + 1;
        }
    }
    arguments.push(expression[start as usize..close as usize].to_vec());
    arguments
}

pub(crate) fn matching_parenthesis(expression: &[Tok], open: i32) -> i32 {
    let mut depth = 0;
    for index in open..expression.len() as i32 {
        if expression[index as usize].is_punct("(") {
            depth += 1;
        } else if expression[index as usize].is_punct(")") {
            depth -= 1;
            if depth == 0 {
                return index;
            }
        }
    }
    -1
}

pub(crate) fn top_level_token(expression: &[Tok], start: i32, end: i32, keyword: &str) -> i32 {
    let mut depth = 0;
    for index in start..end {
        let token = &expression[index as usize];
        if token.is_punct("(") {
            depth += 1;
        } else if token.is_punct(")") {
            depth -= 1;
        } else if depth == 0 && token.is_keyword(keyword) {
            return index;
        }
    }
    -1
}

pub(crate) fn render_string_cast(function: &str, expression: &str) -> String {
    let value = quote_ident("_floci_cast_input");
    let text = format!("{function}({value} AS VARCHAR)");
    format!(
        "list_extract(list_transform([{expression}], {value} -> CASE \
         WHEN typeof({value}) IN ('DOUBLE', 'FLOAT') AND {value} = 0 THEN '0' \
         WHEN typeof({value}) LIKE 'DECIMAL%' AND {text} LIKE '%.%' \
         THEN rtrim(rtrim({text}, '0'), '.') \
         ELSE {text} END), 1)"
    )
}

impl<'a> Translator<'a> {
    pub(crate) fn render_extract(&mut self, open: i32, close: i32) -> Res<String> {
        let inner = self.significant_2(open + 1, close);
        if inner.len() >= 3 {
            let mut from_index = -1;
            for k in (open + 1)..close {
                if self.tokens[k as usize].is_keyword("FROM") {
                    from_index = k;
                    break;
                }
            }
            if from_index < 0 {
                return Ok(format!("EXTRACT({})", self.render(open + 1, close)?));
            }
            let part = jtrim(&self.text_2(open + 1, from_index)).to_uppercase();
            let expr = jtrim(&self.render(from_index + 1, close)?).to_string();
            if let Some(week_offset) = week_start_offset(&part) {
                return Ok(extract_week(&expr, week_offset));
            }
            return Ok(match part.as_str() {
                "DAYOFWEEK" => format!("(dayofweek({expr}) + 1)"),
                "DAYOFYEAR" => format!("dayofyear({expr})"),
                "DATE" => format!("CAST({expr} AS DATE)"),
                _ => format!("EXTRACT({part} FROM {expr})"),
            });
        }
        Ok(format!("EXTRACT({})", self.render(open + 1, close)?))
    }
}

pub(crate) fn extract_week(expression: &str, weekday: i32) -> String {
    let date = format!("CAST({expression} AS DATE)");
    let year_start = format!("make_date(year({date}), 1, 1)");
    let duck_weekday = (weekday + 1) % 7;
    let first_weekday = format!(
        "CAST({year_start} + ((({duck_weekday} - dayofweek({year_start}) + 7) % 7) * INTERVAL 1 DAY) AS DATE)"
    );
    format!(
        "(CASE WHEN {date} < {first_weekday} THEN 0 ELSE (date_diff('day', {first_weekday}, {date}) // 7) + 1 END)"
    )
}

impl<'a> Translator<'a> {
    fn last_top_level_as(&self, start: i32, end: i32) -> i32 {
        let mut as_index = -1;
        let mut depth = 0;
        for k in start..end {
            let t = &self.tokens[k as usize];
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if depth == 0 && t.is_keyword("AS") {
                as_index = k;
            }
        }
        as_index
    }

    pub(crate) fn render_struct(&mut self, open: i32, close: i32) -> Res<String> {
        let ranges = self.argument_ranges(open, close);
        if ranges.is_empty() {
            return Ok("{}".to_string());
        }
        let keyword = self.significant_before(open);
        if self.later_set_operation_item(keyword, close)? {
            let mut values = Vec::new();
            for r in &ranges {
                let as_index = self.last_top_level_as(r[0], r[1]);
                values.push(
                    jtrim(&self.render(r[0], if as_index >= 0 { as_index } else { r[1] })?)
                        .to_string(),
                );
            }
            return Ok(format!("ROW({})", values.join(", ")));
        }
        let inherited_names = self.inherited_array_struct_field_names(open)?;
        let mut sb = String::from("{");
        for (n, r) in ranges.iter().enumerate() {
            let as_index = self.last_top_level_as(r[0], r[1]);
            let expr = if as_index >= 0 {
                jtrim(&self.render(r[0], as_index)?).to_string()
            } else {
                jtrim(&self.render(r[0], r[1])?).to_string()
            };
            let name = if n < inherited_names.len() {
                inherited_names[n].clone()
            } else if as_index >= 0 {
                self.significant_2(as_index + 1, r[1])[0]
                    .identifier_text()
                    .to_string()
            } else {
                let item = self.significant_2(r[0], r[1]);
                if is_path(&item) {
                    item[item.len() - 1].identifier_text().to_string()
                } else {
                    format!("_field_{}", n + 1)
                }
            };
            if n > 0 {
                sb.push_str(", ");
            }
            sb.push_str(&quote_literal(&name));
            sb.push_str(": ");
            sb.push_str(&expr);
        }
        sb.push('}');
        Ok(sb)
    }

    pub(crate) fn later_set_operation_item(&mut self, keyword: i32, close: i32) -> Res<bool> {
        if keyword < 0 || !self.tokens[keyword as usize].is_keyword("STRUCT") {
            return Ok(false);
        }
        let mut start = keyword;
        let mut end = close;
        loop {
            let open = self.significant_before(start);
            let shut = self.next_significant(end + 1, self.tokens.len() as i32);
            if open < 0
                || shut < 0
                || !self.tokens[open as usize].is_punct("(")
                || self.matching_paren(open)? != shut
            {
                break;
            }
            start = open;
            end = shut;
        }
        let depth = self.parenthesis_depth(start)?;
        let select = self.preceding_select(start, depth)?;
        if select < 0 || self.leaves_depth(select, start, depth)? {
            return Ok(false);
        }
        let mut before = self.significant_before(select);
        while before >= 0 && self.tokens[before as usize].is_punct("(") {
            before = self.significant_before(before);
        }
        if before < 0
            || !["UNION", "INTERSECT", "EXCEPT", "ALL", "DISTINCT"]
                .iter()
                .any(|keyword| self.tokens[before as usize].is_keyword(keyword))
        {
            return Ok(false);
        }
        let Some(items) = self.select_items(select) else {
            return Ok(false);
        };
        for item in &items {
            if self.next_significant(item[0], item[1]) != start {
                continue;
            }
            let after = self.next_significant(end + 1, item[1]);
            if after < 0 || self.tokens[after as usize].is_keyword("AS") {
                return Ok(true);
            }
            let after_token = self.tokens[after as usize].clone();
            return Ok(is_name(&after_token) && self.next_significant(after + 1, item[1]) < 0);
        }
        Ok(false)
    }

    pub(crate) fn inherited_array_struct_field_names(
        &mut self,
        struct_open: i32,
    ) -> Res<Vec<String>> {
        let mut array_open = -1;
        let mut bracket_depth = 0;
        let mut i = struct_open - 1;
        while i >= 0 {
            let token = &self.tokens[i as usize];
            if token.is_punct("]") {
                bracket_depth += 1;
            } else if token.is_punct("[") {
                if bracket_depth == 0 {
                    array_open = i;
                    break;
                }
                bracket_depth -= 1;
            }
            i -= 1;
        }
        if array_open < 0 || !self.direct_array_element_struct(array_open, struct_open) {
            return Ok(Vec::new());
        }

        let first_struct = self.next_significant(array_open + 1, struct_open);
        if first_struct < 0 || !self.tokens[first_struct as usize].is_keyword("STRUCT") {
            return Ok(Vec::new());
        }
        let first_open = self.next_significant(first_struct + 1, struct_open + 1);
        if first_open < 0
            || !self.tokens[first_open as usize].is_punct("(")
            || first_open == struct_open
        {
            return Ok(Vec::new());
        }
        let first_close = self.matching_paren(first_open)?;
        if first_close >= struct_open {
            return Ok(Vec::new());
        }

        let mut names = Vec::new();
        let first_ranges = self.argument_ranges(first_open, first_close);
        for (n, range) in first_ranges.iter().enumerate() {
            let as_index = self.last_top_level_as(range[0], range[1]);
            if as_index >= 0 {
                names.push(
                    self.significant_2(as_index + 1, range[1])[0]
                        .identifier_text()
                        .to_string(),
                );
            } else {
                let item = self.significant_2(range[0], range[1]);
                names.push(if is_path(&item) {
                    item[item.len() - 1].identifier_text().to_string()
                } else {
                    format!("_field_{}", n + 1)
                });
            }
        }
        Ok(names)
    }

    pub(crate) fn direct_array_element_struct(
        &mut self,
        array_open: i32,
        struct_open: i32,
    ) -> bool {
        let r#struct = self.previous_significant(struct_open - 1);
        if r#struct < 0 || !self.tokens[r#struct as usize].is_keyword("STRUCT") {
            return false;
        }
        let mut parentheses = 0;
        let mut brackets = 0;
        for i in (array_open + 1)..r#struct {
            let token = &self.tokens[i as usize];
            if token.is_punct("(") {
                parentheses += 1;
            } else if token.is_punct(")") {
                parentheses -= 1;
            } else if token.is_punct("[") {
                brackets += 1;
            } else if token.is_punct("]") {
                brackets -= 1;
            }
        }
        parentheses == 0 && brackets == 0
    }
}

pub(crate) fn translate_type(tokens: &[Tok]) -> Res<String> {
    let r#type = split_closing_angles(tokens);
    let mut pos = 0;
    parse_type_tokens(&r#type, &mut pos)
}

pub(crate) fn split_closing_angles(tokens: &[Tok]) -> Vec<Tok> {
    let mut r#type = Vec::new();
    for t in tokens {
        if t.is_punct(">>") {
            r#type.push(Token::new(Kind::Punct, ">", None));
            r#type.push(Token::new(Kind::Punct, ">", None));
        } else {
            r#type.push(t.clone());
        }
    }
    r#type
}

fn unnamed_field(r#type: &[Tok], pos: i32) -> bool {
    match r#type.get((pos + 1) as usize) {
        None => true,
        Some(after) => {
            after.is_punct(",") || after.is_punct(">") || after.is_punct("<") || after.is_punct("(")
        }
    }
}

impl<'a> Translator<'a> {
    pub(crate) fn positional_cast(
        &mut self,
        function: &str,
        value: &str,
        r#type: &[Tok],
        pos: &mut i32,
        depth: i32,
    ) -> Res<String> {
        let mut probe = *pos;
        let plain = parse_type_tokens(r#type, &mut probe)?;
        if !r#type[*pos as usize..probe as usize]
            .iter()
            .any(|token| token.is_keyword("STRUCT"))
        {
            *pos = probe;
            return Ok(format!("{function}({value} AS {plain})"));
        }
        let head = r#type[*pos as usize].clone();
        let nested =
            ((*pos + 1) as usize) < r#type.len() && r#type[(*pos + 1) as usize].is_punct("<");
        if nested && head.is_keyword("STRUCT") {
            *pos += 2;
            let variable = quote_ident(&format!("_floci_struct_cast_{depth}"));
            let mut fields = Vec::new();
            let mut position = 0;
            while (*pos as usize) < r#type.len() && !r#type[*pos as usize].is_punct(">") {
                if position > 0 {
                    expect(r#type, pos, ",")?;
                }
                position += 1;
                let field_name = if unnamed_field(r#type, *pos) {
                    format!("_field_{position}")
                } else {
                    let name = r#type[*pos as usize].identifier_text().to_string();
                    *pos += 1;
                    name
                };
                let field = self.positional_cast(
                    function,
                    &format!("struct_extract_at({variable}, {position})"),
                    r#type,
                    pos,
                    depth + 1,
                )?;
                fields.push(format!("{} := {field}", quote_ident(&field_name)));
            }
            expect(r#type, pos, ">")?;
            let checked = format!(
                "list_extract(list_value({value}, row({})), 1)",
                vec!["NULL"; fields.len()].join(", ")
            );
            return Ok(format!(
                "list_extract(list_transform([{checked}], {variable} -> CASE WHEN {variable} IS NULL THEN NULL ELSE struct_pack({}) END), 1)",
                fields.join(", ")
            ));
        }
        if nested && head.is_keyword("ARRAY") {
            *pos += 2;
            let variable = quote_ident(&format!("_floci_struct_cast_{depth}"));
            let element = self.positional_cast(function, &variable, r#type, pos, depth + 1)?;
            expect(r#type, pos, ">")?;
            return Ok(format!("list_transform({value}, {variable} -> {element})"));
        }
        Ok(format!(
            "{function}({value} AS {})",
            parse_type_tokens(r#type, pos)?
        ))
    }
}

pub(crate) fn parse_type_tokens(r#type: &[Tok], pos: &mut i32) -> Res<String> {
    let len = r#type.len() as i32;
    if *pos >= len {
        return Ok("VARCHAR".to_string());
    }
    let head = r#type[*pos as usize].clone();
    *pos += 1;
    let name = head.upper();
    if (name == "ARRAY" || name == "STRUCT") && *pos < len && r#type[*pos as usize].is_punct("<") {
        *pos += 1;
        if name == "ARRAY" {
            let element = parse_type_tokens(r#type, pos)?;
            expect(r#type, pos, ">")?;
            return Ok(format!("{element}[]"));
        }
        let mut fields = String::from("STRUCT(");
        let mut first = true;
        let mut position = 0;
        while *pos < len && !r#type[*pos as usize].is_punct(">") {
            if !first {
                expect(r#type, pos, ",")?;
            }
            position += 1;
            let field_name = if unnamed_field(r#type, *pos) {
                format!("_field_{position}")
            } else {
                let name = r#type[*pos as usize].identifier_text().to_string();
                *pos += 1;
                name
            };
            fields.push_str(if first { "" } else { ", " });
            fields.push_str(&quote_ident(&field_name));
            fields.push(' ');
            fields.push_str(&parse_type_tokens(r#type, pos)?);
            first = false;
        }
        expect(r#type, pos, ">")?;
        fields.push(')');
        return Ok(fields);
    }
    let mapped = match name.as_str() {
        "INT64" | "INTEGER" | "INT" | "BIGINT" | "SMALLINT" | "TINYINT" | "BYTEINT" => {
            "BIGINT".to_string()
        }
        "FLOAT64" | "FLOAT" => "DOUBLE".to_string(),
        "BOOL" | "BOOLEAN" => "BOOLEAN".to_string(),
        "STRING" => "VARCHAR".to_string(),
        "BYTES" => "BLOB".to_string(),
        "NUMERIC" | "DECIMAL" | "BIGNUMERIC" | "BIGDECIMAL" => "DECIMAL(38,9)".to_string(),
        "DATE" => "DATE".to_string(),
        "TIME" => "TIME".to_string(),
        "DATETIME" => "TIMESTAMP".to_string(),
        "TIMESTAMP" => "TIMESTAMPTZ".to_string(),
        "JSON" => "JSON".to_string(),
        "INTERVAL" => "INTERVAL".to_string(),
        _ => head.text.clone(),
    };
    if *pos < len && r#type[*pos as usize].is_punct("(") {
        let mut depth = 0;
        while *pos < len {
            let t = r#type[*pos as usize].clone();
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
    Ok(mapped)
}

pub(crate) fn expect(r#type: &[Tok], pos: &mut i32, punct: &str) -> Res<()> {
    if *pos < r#type.len() as i32 && r#type[*pos as usize].is_punct(punct) {
        *pos += 1;
        return Ok(());
    }
    Err(invalid_query(format!(
        "Syntax error in type: expected \"{punct}\""
    )))
}

fn is_ascii_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

impl<'a> Translator<'a> {
    pub(crate) fn render_array_agg(
        &mut self,
        original: &str,
        open: i32,
        close: i32,
    ) -> Res<Option<String>> {
        let mut modifier = -1;
        let mut limit = -1;
        let mut depth = 0;
        for k in (open + 1)..close {
            let t = self.tokens[k as usize].clone();
            if t.is_punct("(") || t.is_punct("[") {
                depth += 1;
            } else if t.is_punct(")") || t.is_punct("]") {
                depth -= 1;
            } else if depth > 0 || self.is_preceded_by_dot(k) {
                continue;
            } else if t.is_keyword("IGNORE") || t.is_keyword("RESPECT") {
                let nulls = self.next_significant(k + 1, close);
                if nulls >= 0 && self.tokens[nulls as usize].is_keyword("NULLS") {
                    modifier = k;
                }
            } else if t.is_keyword("LIMIT") {
                limit = k;
            }
        }
        if modifier < 0 && limit < 0 {
            return Ok(None);
        }
        let over = self.next_significant(close + 1, self.tokens.len() as i32);
        if over >= 0 && self.tokens[over as usize].is_keyword("OVER") {
            return Err(invalid_query(if modifier >= 0 {
                "Analytic function array_agg does not support IGNORE NULLS or RESPECT NULLS."
            } else {
                "LIMIT in arguments is not supported on analytic functions"
            }));
        }
        let body_end = if limit >= 0 { limit } else { close };
        let mut call;
        if modifier < 0 {
            call = format!("{original}({})", jtrim(&self.render(open + 1, body_end)?));
        } else {
            let mut expression_start = self.next_significant(open + 1, modifier);
            if expression_start >= 0
                && self.tokens[expression_start as usize].is_keyword("DISTINCT")
            {
                expression_start += 1;
            }
            let distinct = jtrim(&self.render(open + 1, expression_start)?).to_string();
            let expression = jtrim(&self.render(expression_start, modifier)?).to_string();
            let rest_start = self.next_significant(modifier + 1, close) + 1;
            let rest = jtrim(&self.render(rest_start, body_end)?).to_string();
            let body = jtrim(&format!("{distinct} {expression} {rest}")).to_string();
            call = format!("{original}({body})");
            if self.tokens[modifier as usize].is_keyword("IGNORE") {
                call.push_str(&format!(" FILTER (WHERE ({expression}) IS NOT NULL)"));
            }
        }
        if limit >= 0 {
            call = format!(
                "list_slice({call}, 1, {})",
                self.array_agg_limit(limit, close)?
            );
        }
        Ok(Some(call))
    }

    pub(crate) fn array_agg_limit(&mut self, limit: i32, close: i32) -> Res<String> {
        let value = self.significant_2(limit + 1, close);
        if value.len() == 1 && value[0].kind == Kind::Number && is_ascii_digits(&value[0].text) {
            return Ok(value[0].text.clone());
        }
        if value.len() == 2
            && value[0].is_punct("-")
            && value[1].kind == Kind::Number
            && is_ascii_digits(&value[1].text)
        {
            return Err(invalid_query(
                "LIMIT expects a non-negative integer literal or parameter",
            ));
        }
        if value.len() == 1
            && (value[0].kind == Kind::NamedParam || value[0].kind == Kind::PositionalParam)
        {
            let parameter = jtrim(&self.render(limit + 1, close)?).to_string();
            return Ok(format!(
                "(CASE WHEN ({parameter}) < 0 THEN error('LIMIT value should not be negative') ELSE ({parameter}) END)"
            ));
        }
        Err(invalid_query(
            "LIMIT expects an integer literal or parameter",
        ))
    }

    pub(crate) fn arguments(&mut self, open: i32, close: i32) -> Res<Vec<String>> {
        let mut args = Vec::new();
        for r in self.argument_ranges(open, close) {
            args.push(jtrim(&self.render(r[0], r[1])?).to_string());
        }
        Ok(args)
    }

    pub(crate) fn argument_ranges(&mut self, open: i32, close: i32) -> Vec<Vec<i32>> {
        let mut ranges = Vec::new();
        let mut depth = 0;
        let mut start = open + 1;
        let mut any = false;
        for k in (open + 1)..close {
            let t = &self.tokens[k as usize];
            if t.kind != Kind::Space {
                any = true;
            }
            if t.is_punct("(") || t.is_punct("[") || t.is_punct("{") {
                depth += 1;
            } else if t.is_punct(")") || t.is_punct("]") || t.is_punct("}") {
                depth -= 1;
            } else if depth == 0 && t.is_punct(",") {
                ranges.push(vec![start, k]);
                start = k + 1;
            }
        }
        if any {
            ranges.push(vec![start, close]);
        }
        ranges
    }

    pub(crate) fn render_any_value_having(&mut self, open: i32, close: i32) -> Res<Option<String>> {
        let mut having = -1;
        let mut depth = 0;
        let mut k = open + 1;
        while k < close && having < 0 {
            let t = &self.tokens[k as usize];
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
            } else if depth == 0 && t.is_keyword("HAVING") {
                having = k;
            }
            k += 1;
        }
        if having < 0 {
            return Ok(None);
        }
        let bound = self.next_significant(having + 1, close);
        let max = bound >= 0 && self.tokens[bound as usize].is_keyword("MAX");
        if !max && (bound < 0 || !self.tokens[bound as usize].is_keyword("MIN")) {
            return Err(invalid_query(
                "Syntax error: Expected keyword MAX or keyword MIN",
            ));
        }
        let after = self.next_significant(close + 1, self.tokens.len() as i32);
        if after >= 0 && self.tokens[after as usize].is_keyword("OVER") {
            return Err(invalid_query(
                "HAVING modifier is not supported on analytic functions",
            ));
        }
        let value = jstrip(&self.render(open + 1, having)?).to_string();
        let key = jstrip(&self.render(bound + 1, close)?).to_string();
        let row = format!("_floci_any_value_{}", self.generated_any_value_name);
        self.generated_any_value_name += 1;
        let nan = format!(
            "(typeof({row}.k) IN ('DOUBLE', 'FLOAT') AND isnan(TRY_CAST(CAST({row}.k AS VARCHAR) AS DOUBLE)))"
        );
        let best = format!(
            "{}(list_extract(list_transform([struct_pack(k := ({key}), v := ({value}))], {row} -> CASE WHEN {row}.k IS NULL \
             THEN NULL ELSE struct_pack(z := {}{nan}, k := {row}.k, n := {row}.v IS {}, v := {row}.v) END), 1))",
            if max { "max" } else { "min" },
            if max { "" } else { "NOT " },
            if max { "NOT NULL" } else { "NULL" }
        );
        let winner = format!("{row}_m");
        Ok(Some(format!(
            "list_extract(list_transform([{best}], {winner} -> CASE WHEN {}{winner}.z THEN NULL ELSE {winner}.v END), 1)",
            if max { "" } else { "NOT " }
        )))
    }

    pub(crate) fn is_from_clause(&mut self, index: i32) -> bool {
        self.tokens[index as usize].is_keyword("FROM") && !self.is_distinct_from_operator(index)
    }

    pub(crate) fn is_distinct_from_operator(&mut self, index: i32) -> bool {
        let distinct = self.significant_index_before(index);
        if distinct < 0 || !self.tokens[distinct as usize].is_keyword("DISTINCT") {
            return false;
        }
        let before = self.significant_index_before(distinct);
        before >= 0
            && (self.tokens[before as usize].is_keyword("IS")
                || self.tokens[before as usize].is_keyword("NOT"))
    }

    pub(crate) fn significant_index_before(&mut self, index: i32) -> i32 {
        let mut k = index - 1;
        while k >= 0 {
            if self.tokens[k as usize].kind != Kind::Space {
                return k;
            }
            k -= 1;
        }
        -1
    }

    pub(crate) fn matching_paren(&mut self, open: i32) -> Res<i32> {
        let mut depth = 0;
        for k in open..self.tokens.len() as i32 {
            let t = &self.tokens[k as usize];
            if t.is_punct("(") {
                depth += 1;
            } else if t.is_punct(")") {
                depth -= 1;
                if depth == 0 {
                    return Ok(k);
                }
            }
        }
        Err(invalid_query(
            "Syntax error: Expected \")\" but got end of script",
        ))
    }

    pub(crate) fn matching_bracket(&mut self, open: i32) -> i32 {
        let mut depth = 0;
        for k in open..self.tokens.len() as i32 {
            let token = &self.tokens[k as usize];
            if token.is_punct("[") {
                depth += 1;
            } else if token.is_punct("]") {
                depth -= 1;
                if depth == 0 {
                    return k;
                }
            }
        }
        -1
    }

    pub(crate) fn next_non_space(&mut self, from: i32, end: i32) -> i32 {
        for k in from..end {
            if self.tokens[k as usize].kind != Kind::Space {
                return k;
            }
        }
        -1
    }

    pub(crate) fn next_significant(&mut self, from: i32, end: i32) -> i32 {
        for k in from..end {
            let kind = &self.tokens[k as usize].kind;
            if *kind != Kind::Space && *kind != Kind::Raw {
                return k;
            }
        }
        -1
    }

    pub(crate) fn next_significant_is(&mut self, from: i32, end: i32, punct: &str) -> bool {
        let next = self.next_significant(from, end);
        next >= 0 && self.tokens[next as usize].is_punct(punct)
    }
}

pub(crate) fn quote_path(backtick_content: &str) -> String {
    let parts: Vec<String> = backtick_content.split('.').map(str::to_string).collect();
    quote_segments(&parts)
}

pub(crate) fn quote_segments(segments: &[String]) -> String {
    segments
        .iter()
        .map(|segment| quote_ident(segment))
        .collect::<Vec<_>>()
        .join(".")
}

static TEMPORAL_STRING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}([ T][0-9]{1,2}:[0-9]{2}(:[0-9]{2}(\.[0-9]{1,9})?)?)?[ \t\n\x0B\f\r]*(Z|UTC|[+-][0-9]{1,2}(:?[0-9]{2})?|([A-Za-z][A-Za-z0-9_+-]*(/[A-Za-z0-9_+-]+)*))?)$",
    )
    .expect("valid regex")
});

fn temporal_string_matches(text: &str) -> bool {
    TEMPORAL_STRING
        .captures(text)
        .is_some_and(|captures| captures.get(6).is_none_or(|zone| zone.as_str() != "z"))
}

static LOWERCASE_T: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([0-9]{4}-[0-9]{1,2}-[0-9]{1,2})t([0-9])").expect("valid regex")
});

const DATE_FORM: &str = r"[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}";
const TIME_FORM: &str = r"[ Tt][0-9]{1,2}:[0-9]{1,2}:[0-9]{1,2}(?:\.[0-9]{1,9})?";
static DATE_VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("^(?:{DATE_FORM})$")).expect("valid regex"));
static DATETIME_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!("^(?:{DATE_FORM}(?:{TIME_FORM})?)$")).expect("valid regex")
});
static TIMESTAMP_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:{DATE_FORM}(?:{TIME_FORM})?[ \t\n\x0B\f\r]*(?:[Zz]|[+-][0-9]{{1,2}}(?::?[0-9]{{2}})?|([A-Za-z][A-Za-z0-9_+-]*(?:/[A-Za-z0-9_+-]+)*))?)$"
    ))
    .expect("valid regex")
});

static STRING_LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)^(?:(?:CAST\()?'((?:[^']|'')*)'(?: AS VARCHAR\))?)$").expect("valid regex")
});

fn is_zone_offset(offset: &str) -> bool {
    let Some(digits) = offset.strip_prefix(['+', '-']) else {
        return false;
    };
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let number =
        |range: std::ops::Range<usize>| digits[range].parse::<i32>().expect("ASCII digits");
    let (hours, minutes, seconds) = match digits.len() {
        1 | 2 => (number(0..digits.len()), 0, 0),
        4 => (number(0..2), number(2..4), 0),
        6 => (number(0..2), number(2..4), number(4..6)),
        _ => return false,
    };
    hours <= 18
        && minutes <= 59
        && seconds <= 59
        && hours * 3600 + minutes * 60 + seconds <= 18 * 3600
}

// ponytail: region IDs are looked up in the system tzdb, which may differ from the JDK's bundled one; embed the JDK ID list if they drift.
fn is_zone_region(zone: &str) -> bool {
    if zone.starts_with("posix/") || zone.starts_with("right/") || zone == "posixrules" {
        return false;
    }
    let mut path = std::path::PathBuf::from("/usr/share/zoneinfo");
    for component in zone.split('/') {
        let exact = std::fs::read_dir(&path)
            .map(|entries| {
                entries
                    .flatten()
                    .any(|entry| entry.file_name() == component)
            })
            .unwrap_or(false);
        if !exact {
            return false;
        }
        path.push(component);
    }
    let mut magic = [0u8; 4];
    std::fs::File::open(&path)
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut magic))
        .is_ok_and(|()| &magic == b"TZif")
}

fn is_zone_id(zone: &str) -> bool {
    if matches!(zone, "Z" | "UTC" | "GMT" | "UT") {
        return true;
    }
    for prefix in ["UTC", "GMT", "UT"] {
        if let Some(offset) = zone.strip_prefix(prefix)
            && (offset.starts_with('+') || offset.starts_with('-'))
        {
            return is_zone_offset(offset);
        }
    }
    zone.len() >= 2 && is_zone_region(zone)
}

fn java_double(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    let a = x.abs();
    if a == 0.0 {
        return format!("{sign}0.0");
    }
    let sci = format!("{a:e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits = mant.replace('.', "");
    if (1e-3..1e7).contains(&a) {
        if exp >= 0 {
            let int_len = exp as usize + 1;
            let padded = format!("{digits:0<int_len$}");
            let (int, frac) = padded.split_at(int_len);
            return format!("{sign}{int}.{}", if frac.is_empty() { "0" } else { frac });
        }
        return format!("{sign}0.{}{digits}", "0".repeat((-exp - 1) as usize));
    }
    let (first, rest) = digits.split_at(1);
    format!(
        "{sign}{first}.{}E{exp}",
        if rest.is_empty() { "0" } else { rest }
    )
}

fn java_parse_double(text: &str) -> Option<f64> {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if unsigned == "Infinity" || unsigned == "NaN" {
        return text.replace("Infinity", "inf").parse().ok();
    }
    let body = unsigned
        .strip_suffix(['f', 'F', 'd', 'D'])
        .unwrap_or(unsigned);
    if !body
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return None;
    }
    let number = &text[..text.len() - (unsigned.len() - body.len())];
    number.parse().ok()
}

fn big_decimal_plain_string(text: &str) -> Option<String> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (significand, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (&unsigned[..at], &unsigned[at + 1..]),
        None => (unsigned, ""),
    };
    let exponent: i64 = if unsigned.len() == significand.len() {
        0
    } else {
        let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        exponent.parse().ok()?
    };
    let (int_part, fraction) = significand.split_once('.').unwrap_or((significand, ""));
    if int_part.len() + fraction.len() == 0
        || !int_part
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let scale = fraction.len() as i64 - exponent;
    if i32::try_from(scale).is_err() {
        return None;
    }
    let all_digits = format!("{int_part}{fraction}");
    let unscaled = all_digits.trim_start_matches('0');
    let unscaled = if unscaled.is_empty() { "0" } else { unscaled };
    let sign = if negative && unscaled != "0" { "-" } else { "" };
    if scale == 0 {
        return Some(format!("{sign}{unscaled}"));
    }
    if scale < 0 {
        if unscaled == "0" {
            return Some("0".to_string());
        }
        return Some(format!("{sign}{unscaled}{}", "0".repeat((-scale) as usize)));
    }
    let scale = scale as usize;
    if unscaled.len() > scale {
        let (int, frac) = unscaled.split_at(unscaled.len() - scale);
        return Some(format!("{sign}{int}.{frac}"));
    }
    Some(format!(
        "{sign}0.{}{unscaled}",
        "0".repeat(scale - unscaled.len())
    ))
}

fn java_to_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if !n.is_i64() && !n.is_u64() => java_double(f),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

impl QueryParameters {
    pub(crate) fn lowercase_temporal(literal: &str) -> Option<String> {
        let value = Self::string_literal_value(Some(literal))?;
        let mut normalized = LOWERCASE_T.replacen(&value, 1, "${1}T${2}").into_owned();
        if normalized.ends_with('z') {
            normalized.pop();
            normalized.push('Z');
        }
        if normalized != value && temporal_string_matches(&normalized) {
            Some(normalized)
        } else {
            None
        }
    }

    pub(crate) fn require_temporal_value(value: &str, r#type: &str) -> Res<()> {
        match r#type {
            "DATE" => {
                if !DATE_VALUE.is_match(value) {
                    return Err(invalid_query(format!("Invalid date: '{value}'")));
                }
            }
            "DATETIME" => {
                if !DATETIME_VALUE.is_match(value) {
                    return Err(invalid_query(format!(
                        "Invalid datetime string \"{value}\""
                    )));
                }
            }
            "TIMESTAMP" => {
                let Some(captures) = TIMESTAMP_VALUE.captures(value) else {
                    return Err(invalid_query(format!("Invalid timestamp: '{value}'")));
                };
                if let Some(zone) = captures.get(1).map(|m| m.as_str())
                    && zone != "UTC"
                    && !is_zone_id(zone)
                {
                    return Err(invalid_query(format!("Invalid time zone: {zone}")));
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(crate) fn string_literal_value(literal: Option<&str>) -> Option<String> {
        let captures = STRING_LITERAL.captures(literal?)?;
        Some(captures[1].replace("''", "'"))
    }

    pub(crate) fn has_float(&self) -> bool {
        self.parameters
            .iter()
            .any(|p| Self::is_float_type(p.get("parameterType")))
    }

    pub(crate) fn is_float_type(r#type: Option<&Value>) -> bool {
        let Some(map) = r#type.and_then(Value::as_object) else {
            return false;
        };
        let type_name = map.get("type").and_then(Value::as_str);
        if type_name == Some("FLOAT64")
            || type_name == Some("FLOAT")
            || Self::is_float_type(map.get("arrayType"))
        {
            return true;
        }
        map.get("structTypes")
            .and_then(Value::as_array)
            .is_some_and(|fields| {
                fields.iter().any(|f| {
                    f.as_object()
                        .is_some_and(|field| Self::is_float_type(field.get("type")))
                })
            })
    }

    pub(crate) fn named(&self, name: &str) -> Res<String> {
        for p in &self.parameters {
            if let Some(Value::String(n)) = p.get("name")
                && equals_ignore_case(n, name)
            {
                return Self::literal(
                    &Self::as_map(p.get("parameterType")),
                    &Self::as_map(p.get("parameterValue")),
                );
            }
        }
        Err(invalid_query(format!("Query parameter '{name}' not found")))
    }

    pub(crate) fn next_positional(&self) -> Res<String> {
        if !self.positional
            && !self.parameters.is_empty()
            && self.parameters[0].get("name").is_some_and(|n| !n.is_null())
        {
            return Err(invalid_query(
                "Positional parameters are not allowed when parameterMode is NAMED",
            ));
        }
        let next = self.next_positional.get();
        if next >= self.parameters.len() as i32 {
            return Err(invalid_query(
                "Too few positional query parameters were supplied",
            ));
        }
        self.next_positional.set(next + 1);
        let p = &self.parameters[next as usize];
        Self::literal(
            &Self::as_map(p.get("parameterType")),
            &Self::as_map(p.get("parameterValue")),
        )
    }

    pub(crate) fn as_map(o: Option<&Value>) -> serde_json::Map<String, Value> {
        o.and_then(Value::as_object).cloned().unwrap_or_default()
    }

    fn type_name(r#type: &serde_json::Map<String, Value>) -> String {
        match r#type.get("type") {
            Some(Value::String(s)) => jupper(s),
            _ => "STRING".to_string(),
        }
    }

    pub(crate) fn literal(
        r#type: &serde_json::Map<String, Value>,
        value: &serde_json::Map<String, Value>,
    ) -> Res<String> {
        let type_name = Self::type_name(r#type);
        if value.get("value").is_some_and(Value::is_null) {
            return Ok(format!("CAST(NULL AS {})", Self::duck_type_of(r#type)));
        }
        if type_name == "ARRAY" {
            let element_type = Self::as_map(r#type.get("arrayType"));
            let duck_element = Self::duck_type_of(&element_type);
            let Some(list) = value.get("arrayValues").and_then(Value::as_array) else {
                return Ok(format!("CAST(NULL AS {duck_element}[])"));
            };
            if list.is_empty() {
                return Ok(format!("CAST([] AS {duck_element}[])"));
            }
            let mut sb = String::from("[");
            for (n, element) in list.iter().enumerate() {
                if n > 0 {
                    sb.push_str(", ");
                }
                sb.push_str(&Self::literal(&element_type, &Self::as_map(Some(element)))?);
            }
            sb.push(']');
            return Ok(sb);
        }
        if type_name == "STRUCT" {
            let struct_values = Self::as_map(value.get("structValues"));
            let Some(fields) = r#type.get("structTypes").and_then(Value::as_array) else {
                return Ok("NULL".to_string());
            };
            let mut sb = String::from("{");
            for (n, field) in fields.iter().enumerate() {
                let field = Self::as_map(Some(field));
                let field_name = match field.get("name") {
                    Some(Value::String(s)) => s.clone(),
                    _ => format!("_field_{}", n + 1),
                };
                if n > 0 {
                    sb.push_str(", ");
                }
                sb.push_str(&quote_literal(&field_name));
                sb.push_str(": ");
                sb.push_str(&Self::literal(
                    &Self::as_map(field.get("type")),
                    &Self::as_map(struct_values.get(&field_name)),
                )?);
            }
            sb.push('}');
            return Ok(sb);
        }
        let duck_type = Self::duck_type_of(r#type);
        let raw = match value.get("value") {
            None | Some(Value::Null) => return Ok(format!("CAST(NULL AS {duck_type})")),
            Some(raw) => raw,
        };
        let text = java_to_string(raw);
        let invalid =
            || invalid_query(format!("Invalid {type_name} query parameter value: {text}"));
        Ok(match type_name.as_str() {
            "INT64" | "INTEGER" => {
                let n: i64 = jtrim(&text).parse().map_err(|_| invalid())?;
                format!("CAST({n} AS BIGINT)")
            }
            "FLOAT64" | "FLOAT" => Self::float_literal(jtrim(&text)).map_err(|_| invalid())?,
            "BOOL" | "BOOLEAN" => Self::bool_literal(jtrim(&text), &type_name)?,
            "NUMERIC" | "BIGNUMERIC" => {
                let plain = big_decimal_plain_string(jtrim(&text)).ok_or_else(invalid)?;
                format!("CAST({} AS DECIMAL(38,9))", quote_literal(&plain))
            }
            "BYTES" => format!("from_base64({})", quote_literal(&text)),
            "STRING" => {
                if temporal_string_matches(&text) {
                    quote_literal(&text)
                } else {
                    format!("CAST({} AS {duck_type})", quote_literal(&text))
                }
            }
            _ => format!("CAST({} AS {duck_type})", quote_literal(&text)),
        })
    }

    pub(crate) fn bool_literal(text: &str, type_name: &str) -> Res<String> {
        if equals_ignore_case(text, "true") {
            return Ok("TRUE".to_string());
        }
        if equals_ignore_case(text, "false") {
            return Ok("FALSE".to_string());
        }
        Err(invalid_query(format!(
            "Invalid {type_name} query parameter value: {text}"
        )))
    }

    pub(crate) fn float_literal(text: &str) -> Res<String> {
        Ok(match jlower(text).as_str() {
            "nan" => "CAST('NaN' AS DOUBLE)".to_string(),
            "inf" | "+inf" | "infinity" => "CAST('Infinity' AS DOUBLE)".to_string(),
            "-inf" | "-infinity" => "CAST('-Infinity' AS DOUBLE)".to_string(),
            _ => {
                let Some(number) = java_parse_double(text) else {
                    return Err(invalid_query(format!("NumberFormatException: {text}")));
                };
                format!("CAST({} AS DOUBLE)", java_double(number))
            }
        })
    }

    pub(crate) fn duck_type_of(r#type: &serde_json::Map<String, Value>) -> String {
        let type_name = Self::type_name(r#type);
        if type_name == "ARRAY" {
            return format!(
                "{}[]",
                Self::duck_type_of(&Self::as_map(r#type.get("arrayType")))
            );
        }
        if type_name == "STRUCT"
            && let Some(fields) = r#type.get("structTypes").and_then(Value::as_array)
        {
            let mut sb = String::from("STRUCT(");
            for (n, field) in fields.iter().enumerate() {
                let field = Self::as_map(Some(field));
                let name = match field.get("name") {
                    None => format!("_field_{}", n + 1),
                    Some(Value::Null) => "null".to_string(),
                    Some(other) => java_to_string(other),
                };
                if n > 0 {
                    sb.push_str(", ");
                }
                sb.push_str(&quote_ident(&name));
                sb.push(' ');
                sb.push_str(&Self::duck_type_of(&Self::as_map(field.get("type"))));
            }
            sb.push(')');
            return sb;
        }
        match type_name.as_str() {
            "INT64" | "INTEGER" => "BIGINT",
            "FLOAT64" | "FLOAT" => "DOUBLE",
            "BOOL" | "BOOLEAN" => "BOOLEAN",
            "NUMERIC" | "BIGNUMERIC" => "DECIMAL(38,9)",
            "BYTES" => "BLOB",
            "DATE" => "DATE",
            "TIME" => "TIME",
            "DATETIME" => "TIMESTAMP",
            "TIMESTAMP" => "TIMESTAMPTZ",
            "JSON" => "JSON",
            _ => "VARCHAR",
        }
        .to_string()
    }
}
