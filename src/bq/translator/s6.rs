use super::*;

pub(crate) const UNKNOWN_TEMPORAL: &str = "";

impl<'a> Translator<'a> {
    pub(crate) fn sibling_numeric(&mut self, start: i32, end: i32) -> Res<bool> {
        let left = self.significant_before(start);
        let right = self.next_significant(end + 1, self.tokens.len() as i32);
        if left < 0 || right < 0 {
            return Ok(false);
        }
        let l = self.tokens[left as usize].clone();
        if l.is_keyword("THEN") || l.is_keyword("ELSE") {
            return self.case_result_numeric(left);
        }
        let r = self.tokens[right as usize].clone();
        if !(l.is_punct("(") || l.is_punct(",") || l.is_punct("["))
            || !(r.is_punct(")") || r.is_punct(",") || r.is_punct("]"))
        {
            return Ok(false);
        }
        let open = if l.is_punct(",") {
            self.opener_before(left)
        } else {
            left
        };
        if open < 0 {
            return Ok(false);
        }
        let array = self.tokens[open as usize].is_punct("[");
        let name = self.significant_before(open);
        if !array
            && (name < 0
                || !COMMON_TYPE_FUNCTIONS.contains(self.tokens[name as usize].upper().as_str()))
        {
            return Ok(false);
        }
        let close = if array {
            self.matching_bracket(open)
        } else {
            self.matching_paren(open)?
        };
        let args = self.argument_ranges(open, close);
        let conditional = !array && self.tokens[name as usize].is_keyword("IF");
        for arg in args.iter().skip(if conditional { 1 } else { 0 }) {
            if (arg[1] <= start || arg[0] > end) && self.value_numeric(arg[0], arg[1])? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn opener_before(&mut self, index: i32) -> i32 {
        let mut depth = 0;
        let mut i = index - 1;
        while i >= 0 {
            let token = &self.tokens[i as usize];
            if token.is_punct(")") || token.is_punct("]") {
                depth += 1;
            } else if token.is_punct("(") || token.is_punct("[") {
                if depth == 0 {
                    return i;
                }
                depth -= 1;
            }
            i -= 1;
        }
        -1
    }

    pub(crate) fn case_result_numeric(&mut self, keyword: i32) -> Res<bool> {
        let depth = self.parenthesis_depth(keyword)?;
        let mut case_start = -1;
        let mut nesting = 0;
        let mut i = keyword - 1;
        while i >= 0 {
            if self.parenthesis_depth(i)? != depth {
                i -= 1;
                continue;
            }
            if self.tokens[i as usize].is_keyword("END") {
                nesting += 1;
            } else if self.tokens[i as usize].is_keyword("CASE") {
                if nesting == 0 {
                    case_start = i;
                    break;
                }
                nesting -= 1;
            }
            i -= 1;
        }
        if case_start < 0 {
            return Ok(false);
        }
        let own = self.next_significant(keyword + 1, self.tokens.len() as i32);
        nesting = 0;
        let mut result_start = -1;
        let mut i = case_start + 1;
        while i < self.tokens.len() as i32 {
            if self.parenthesis_depth(i)? != depth {
                i += 1;
                continue;
            }
            let token = self.tokens[i as usize].clone();
            if nesting == 0
                && result_start >= 0
                && (token.is_keyword("WHEN") || token.is_keyword("ELSE") || token.is_keyword("END"))
            {
                if result_start != own && self.value_numeric(result_start, i)? {
                    return Ok(true);
                }
                result_start = -1;
            }
            if nesting == 0 && (token.is_keyword("THEN") || token.is_keyword("ELSE")) {
                result_start = self.next_significant(i + 1, self.tokens.len() as i32);
            }
            if token.is_keyword("CASE") {
                nesting += 1;
            } else if token.is_keyword("END") {
                if nesting == 0 {
                    break;
                }
                nesting -= 1;
            }
            i += 1;
        }
        Ok(false)
    }

    pub(crate) fn value_numeric(&mut self, start: i32, end: i32) -> Res<bool> {
        Ok(self.value_type(start, end)?.type_ == DecimalType::Numeric)
    }

    pub(crate) fn value_type(&mut self, start: i32, end: i32) -> Res<Typed> {
        let mut operands: Vec<Vec<i32>> = vec![];
        let mut operators: Vec<String> = vec![];
        let mut at = self.next_significant(start, end);
        while at >= 0 && at < end {
            let operand_first = at;
            if self.tokens[at as usize].is_punct("-") || self.tokens[at as usize].is_punct("+") {
                at = self.next_significant(at + 1, end);
                if at < 0 {
                    return Ok(Typed::OTHER);
                }
            }
            let operand_last = if self.tokens[at as usize].is_punct("(") {
                self.matching_paren(at)?
            } else {
                self.operand_end(at)?
            };
            if operand_last < at || operand_last >= end {
                return Ok(Typed::OTHER);
            }
            operands.push(vec![operand_first, operand_last]);
            let op = self.next_significant(operand_last + 1, end);
            if op < 0 {
                break;
            }
            if !self.chain_operator(op) {
                return Ok(Typed::OTHER);
            }
            operators.push(self.tokens[op as usize].text.clone());
            at = self.next_significant(op + 1, end);
        }
        if operands.is_empty() || operators.len() >= operands.len() {
            return Ok(Typed::OTHER);
        }
        let sides = self.chain_sides(&operands, &operators, &mut IndexMap::new())?;
        Ok(if sides.len() == 1 {
            sides[0].clone()
        } else {
            Typed::OTHER
        })
    }

    pub(crate) fn visibly_numeric(&mut self, mut start: i32, end: i32) -> Res<bool> {
        if self.tokens[start as usize].is_punct("-") || self.tokens[start as usize].is_punct("+") {
            start = self.next_significant(start + 1, end + 1);
            if start < 0 {
                return Ok(false);
            }
        }
        let first = self.tokens[start as usize].clone();
        if first.is_punct("(") && self.matching_paren(start)? == end {
            return self.value_numeric(start + 1, end);
        }
        if first.kind == Kind::NamedParam {
            return Ok(
                start == end && numeric_parameter(Some(&self.parameters.named(first.val())?))
            );
        }
        if first.kind == Kind::PositionalParam {
            return Ok(start == end && numeric_parameter(first.value.as_deref()));
        }
        if first.kind == Kind::Ident
            && NUMERIC_TYPE_NAMES.contains(first.upper().as_str())
            && self.tokens[end as usize].kind == Kind::String
        {
            return Ok(true);
        }
        if first.kind == Kind::String && start == end {
            let type_ = self.significant_before(start);
            return Ok(type_ >= 0
                && self.tokens[type_ as usize].kind == Kind::Ident
                && NUMERIC_TYPE_NAMES.contains(self.tokens[type_ as usize].upper().as_str()));
        }
        if self.tokens[end as usize].is_punct(")") && first.kind == Kind::Ident {
            let open = self.next_significant(start + 1, end);
            if open < 0 || !self.tokens[open as usize].is_punct("(") {
                return Ok(false);
            }
            if first.is_keyword("CAST") || first.is_keyword("SAFE_CAST") {
                let depth = self.parenthesis_depth(open)? + 1;
                for i in open + 1..end {
                    if self.parenthesis_depth(i)? == depth
                        && self.tokens[i as usize].is_keyword("AS")
                    {
                        let type_ = self.next_significant(i + 1, end);
                        return Ok(type_ >= 0
                            && NUMERIC_TYPE_NAMES
                                .contains(self.tokens[type_ as usize].upper().as_str()));
                    }
                }
                return Ok(false);
            }
            if NUMERIC_KEEPING_FUNCTIONS.contains(first.upper().as_str()) {
                let args = self.argument_ranges(open, end);
                if args.is_empty() {
                    return Ok(false);
                }
                let mut argument = args[0][0];
                let modifier = self.next_significant(argument, args[0][1]);
                if modifier >= 0 && self.tokens[modifier as usize].is_keyword("DISTINCT") {
                    argument = modifier + 1;
                }
                return self.value_numeric(argument, args[0][1]);
            }
            return Ok(false);
        }
        let mut path: Vec<String> = vec![];
        for i in start..=end {
            let token = &self.tokens[i as usize];
            if token.kind == Kind::Ident || token.kind == Kind::Qident {
                path.push(token.identifier_text().to_string());
            } else if !token.is_punct(".") && token.kind != Kind::Space {
                return Ok(false);
            }
        }
        if path.is_empty() {
            return Ok(false);
        }
        let select = self.containing_select(start)?;
        let field = if select < 0 {
            self.dml_column_field(&path)?
        } else {
            self.source_column_field(select, &path)?
        };
        if field.is_none()
            && path.len() == 1
            && self
                .numeric_udf_parameters
                .contains(&path[0].to_lowercase())
        {
            return Ok(true);
        }
        Ok(field.is_some_and(|f| {
            f.mode.as_deref() != Some("REPEATED")
                && f.type_
                    .as_deref()
                    .is_some_and(|t| t == "NUMERIC" || t == "BIGNUMERIC")
        }))
    }

    pub(crate) fn assigned_value(&mut self, start: i32, end: i32) -> Res<bool> {
        let verb = self.next_significant(0, self.tokens.len() as i32);
        if verb < 0
            || !(self.tokens[verb as usize].is_keyword("INSERT")
                || self.tokens[verb as usize].is_keyword("UPDATE")
                || self.tokens[verb as usize].is_keyword("MERGE"))
        {
            return Ok(false);
        }
        let left = self.significant_before(start);
        let right = self.next_significant(end + 1, self.tokens.len() as i32);
        if left < 0 {
            return Ok(false);
        }
        let closes = right < 0 || {
            let r = &self.tokens[right as usize];
            r.is_punct(",")
                || r.is_punct(")")
                || r.is_keyword("WHERE")
                || r.is_keyword("WHEN")
                || r.is_keyword("FROM")
        };
        if !closes {
            return Ok(false);
        }
        if self.tokens[left as usize].is_punct("=") {
            let column = self.significant_before(left);
            let before = if column < 0 {
                -1
            } else {
                let s = self.operand_start(column)?;
                self.significant_before(s)
            };
            return Ok(before >= 0
                && (self.tokens[before as usize].is_keyword("SET")
                    || self.tokens[before as usize].is_punct(",")));
        }
        if !self.tokens[left as usize].is_punct("(") && !self.tokens[left as usize].is_punct(",") {
            return Ok(false);
        }
        let mut open = if self.tokens[left as usize].is_punct("(") {
            left
        } else {
            self.opener_before(left)
        };
        while open >= 0 {
            let before = self.significant_before(open);
            if before < 0 {
                return Ok(false);
            }
            if self.tokens[before as usize].is_keyword("VALUES") {
                return Ok(true);
            }
            if !self.tokens[before as usize].is_punct(",") {
                return Ok(false);
            }
            let previous = self.significant_before(before);
            if previous < 0 || !self.tokens[previous as usize].is_punct(")") {
                return Ok(false);
            }
            open = self.opening_for(previous, "(", ")")?;
        }
        Ok(false)
    }
}

pub(crate) fn numeric_parameter(rendered: Option<&str>) -> bool {
    rendered.is_some_and(|r| r.contains(" AS DECIMAL") || r.contains(" AS NUMERIC"))
}

impl<'a> Translator<'a> {
    pub(crate) fn coerce_lowercase_temporal_parameters(&mut self) -> Res<()> {
        let mut i = 0;
        while i < self.tokens.len() as i32 {
            let t = self.tokens[i as usize].clone();
            if t.kind != Kind::NamedParam && t.kind != Kind::PositionalParam {
                i += 1;
                continue;
            }
            let literal = if t.kind == Kind::NamedParam {
                Some(self.parameters.named(t.val())?)
            } else {
                t.value.clone()
            };
            let value = QueryParameters::string_literal_value(literal.as_deref());
            let type_ = match &value {
                None => None,
                Some(_) => self.compared_temporal_type(i)?,
            };
            let Some(type_) = type_ else {
                i += 1;
                continue;
            };
            QueryParameters::require_temporal_value(value.as_deref().expect("value"), &type_)?;
            let normalized =
                QueryParameters::lowercase_temporal(literal.as_deref().expect("literal"));
            if let Some(normalized) = normalized {
                self.tokens[i as usize] = Token::raw(crate::bq::meta::quote_literal(&normalized));
            }
            i += 1;
        }
        Ok(())
    }

    pub(crate) fn compared_temporal_type(&mut self, param: i32) -> Res<Option<String>> {
        let size = self.tokens.len() as i32;
        let mut first = param;
        let mut last = param;
        loop {
            let open = self.significant_before(first);
            let close = self.next_significant(last + 1, size);
            if open < 0
                || close < 0
                || !self.tokens[open as usize].is_punct("(")
                || !self.tokens[close as usize].is_punct(")")
                || self.matching_paren(open)? != close
                || !self.grouping_parenthesis(open)
            {
                break;
            }
            first = open;
            last = close;
        }
        let before = self.significant_before(first);
        let after = self.next_significant(last + 1, size);
        if after >= 0 && is_comparison(&self.tokens[after as usize]) {
            let s = self.next_significant(after + 1, size);
            return self.starts_temporal(s);
        }
        let distinct_from = if after >= 0 && self.tokens[after as usize].is_keyword("IS") {
            self.distinct_from(after)
        } else {
            -1
        };
        if distinct_from >= 0 {
            let s = self.next_significant(distinct_from + 1, size);
            return self.starts_temporal(s);
        }
        if before < 0 {
            return Ok(None);
        }
        if is_comparison(&self.tokens[before as usize]) {
            let e = self.significant_before(before);
            return self.ends_temporal(e);
        }
        if self.tokens[before as usize].is_keyword("FROM") {
            let distinct = self.significant_before(before);
            let is = if distinct >= 0 && self.tokens[distinct as usize].is_keyword("DISTINCT") {
                let b = self.significant_before(distinct);
                self.skip_not(b)
            } else {
                -1
            };
            if is >= 0 && self.tokens[is as usize].is_keyword("IS") {
                let e = self.significant_before(is);
                return self.ends_temporal(e);
            }
            return Ok(None);
        }
        if self.tokens[before as usize].is_keyword("IN") {
            let b = self.significant_before(before);
            let e = self.skip_not(b);
            return self.ends_temporal(e);
        }
        if self.tokens[before as usize].is_punct("(") || self.tokens[before as usize].is_punct(",")
        {
            let open = if self.tokens[before as usize].is_punct("(") {
                before
            } else {
                self.opener_before(before)
            };
            let in_ = if open < 0 || !self.tokens[open as usize].is_punct("(") {
                -1
            } else {
                self.significant_before(open)
            };
            if in_ >= 0 && self.tokens[in_ as usize].is_keyword("IN") {
                let b = self.significant_before(in_);
                let e = self.skip_not(b);
                return self.ends_temporal(e);
            }
            return Ok(None);
        }
        if self.tokens[before as usize].is_keyword("BETWEEN") {
            let b = self.significant_before(before);
            let e = self.skip_not(b);
            return self.ends_temporal(e);
        }
        if self.tokens[before as usize].is_keyword("AND") {
            let b = self.significant_before(before);
            let low = self.operand_start(b)?;
            let between = if low < 0 {
                -1
            } else {
                self.significant_before(low)
            };
            if between >= 0 && self.tokens[between as usize].is_keyword("BETWEEN") {
                let b = self.significant_before(between);
                let e = self.skip_not(b);
                return self.ends_temporal(e);
            }
            return Ok(None);
        }
        Ok(None)
    }

    pub(crate) fn distinct_from(&mut self, is: i32) -> i32 {
        let size = self.tokens.len() as i32;
        let mut next = self.next_significant(is + 1, size);
        if next >= 0 && self.tokens[next as usize].is_keyword("NOT") {
            next = self.next_significant(next + 1, size);
        }
        let from = if next >= 0 && self.tokens[next as usize].is_keyword("DISTINCT") {
            self.next_significant(next + 1, size)
        } else {
            -1
        };
        if from >= 0 && self.tokens[from as usize].is_keyword("FROM") {
            from
        } else {
            -1
        }
    }

    pub(crate) fn skip_not(&mut self, index: i32) -> i32 {
        if index >= 0 && self.tokens[index as usize].is_keyword("NOT") {
            self.significant_before(index)
        } else {
            index
        }
    }

    pub(crate) fn operand_start(&mut self, end: i32) -> Res<i32> {
        if end < 0 {
            return Ok(-1);
        }
        let token = self.tokens[end as usize].clone();
        if token.is_punct(")") {
            let open = self.opening_for(end, "(", ")")?;
            let name = if open < 0 {
                -1
            } else {
                self.significant_before(open)
            };
            return Ok(
                if name >= 0 && self.tokens[name as usize].kind == Kind::Ident {
                    name
                } else {
                    open
                },
            );
        }
        let mut before = self.significant_before(end);
        if token.kind == Kind::String
            && before >= 0
            && TEMPORAL_TYPES.contains(self.tokens[before as usize].upper().as_str())
        {
            return Ok(before);
        }
        let mut start = end;
        while before >= 1 && self.tokens[before as usize].is_punct(".") {
            start = self.significant_before(before);
            before = if start < 0 {
                -1
            } else {
                self.significant_before(start)
            };
        }
        Ok(start)
    }

    pub(crate) fn ends_temporal(&mut self, end: i32) -> Res<Option<String>> {
        if end >= 0 && self.tokens[end as usize].is_punct(")") {
            let open = self.opening_for(end, "(", ")")?;
            if open >= 0 && self.grouping_parenthesis(open) {
                let t = self.grouped_operand_temporal(open, end)?;
                return Ok(self.in_arithmetic(open, end, t.as_deref()));
            }
        }
        let start = self.operand_start(end)?;
        if start >= 0 {
            let t = self.operand_temporal(start, end)?;
            return Ok(self.in_arithmetic(start, end, t.as_deref()));
        }
        Ok(None)
    }

    pub(crate) fn starts_temporal(&mut self, start: i32) -> Res<Option<String>> {
        if start < 0 {
            return Ok(None);
        }
        if self.tokens[start as usize].is_punct("(") && self.grouping_parenthesis(start) {
            let close = self.matching_paren(start)?;
            let t = self.grouped_operand_temporal(start, close)?;
            return Ok(self.in_arithmetic(start, close, t.as_deref()));
        }
        let end = self.operand_end(start)?;
        if end >= start {
            let t = self.operand_temporal(start, end)?;
            return Ok(self.in_arithmetic(start, end, t.as_deref()));
        }
        Ok(None)
    }

    pub(crate) fn in_arithmetic(
        &mut self,
        start: i32,
        end: i32,
        type_: Option<&str>,
    ) -> Option<String> {
        let type_ = type_?;
        let before = self.significant_before(start);
        let after = self.next_significant(end + 1, self.tokens.len() as i32);
        let arithmetic = before >= 0
            && (self.tokens[before as usize].is_punct("+")
                || self.tokens[before as usize].is_punct("-"))
            || after >= 0
                && (self.tokens[after as usize].is_punct("+")
                    || self.tokens[after as usize].is_punct("-"));
        Some(if arithmetic {
            UNKNOWN_TEMPORAL.to_string()
        } else {
            type_.to_string()
        })
    }

    pub(crate) fn grouping_parenthesis(&mut self, open: i32) -> bool {
        let before = self.significant_before(open);
        before < 0 || !is_name(&self.tokens[before as usize])
    }

    pub(crate) fn grouped_operand_temporal(
        &mut self,
        open: i32,
        close: i32,
    ) -> Res<Option<String>> {
        let inner = self.next_significant(open + 1, close);
        let inner_end = self.significant_before(close);
        if inner < 0 || inner_end < inner {
            return Ok(None);
        }
        if self.tokens[inner as usize].is_punct("(")
            && self.matching_paren(inner)? == inner_end
            && self.grouping_parenthesis(inner)
        {
            return self.grouped_operand_temporal(inner, inner_end);
        }
        if self.operand_end(inner)? == inner_end {
            self.operand_temporal(inner, inner_end)
        } else {
            Ok(None)
        }
    }

    pub(crate) fn operand_end(&mut self, start: i32) -> Res<i32> {
        let size = self.tokens.len() as i32;
        let mut end = start;
        let mut next = self.next_significant(start + 1, size);
        if next >= 0 && self.tokens[next as usize].is_punct("(") {
            end = self.matching_paren(next)?;
        } else if next >= 0 && self.tokens[next as usize].kind == Kind::String {
            end = next;
        } else {
            while next >= 0 && self.tokens[next as usize].is_punct(".") {
                let part = self.next_significant(next + 1, size);
                if part < 0 {
                    break;
                }
                end = part;
                next = self.next_significant(part + 1, size);
            }
        }
        Ok(end)
    }

    pub(crate) fn operand_temporal(&mut self, start: i32, end: i32) -> Res<Option<String>> {
        let first = self.tokens[start as usize].clone();
        if first.kind != Kind::Ident && first.kind != Kind::Qident {
            return Ok(None);
        }
        let unquoted = first.kind == Kind::Ident;
        if start == end
            && unquoted
            && TEMPORAL_FUNCTIONS.contains(first.upper().as_str())
            && first.upper().starts_with("CURRENT_")
        {
            return Ok(Some(temporal_function_type(&first.upper())));
        }
        if self.tokens[end as usize].kind == Kind::String {
            return Ok(
                if unquoted && TEMPORAL_TYPES.contains(first.upper().as_str()) {
                    Some(first.upper())
                } else {
                    None
                },
            );
        }
        if self.tokens[end as usize].is_punct(")") {
            if first.is_keyword("CAST") || first.is_keyword("SAFE_CAST") {
                let type_ = self.significant_before(end);
                let as_ = if type_ < 0 {
                    -1
                } else {
                    self.significant_before(type_)
                };
                return Ok(
                    if as_ >= 0
                        && self.tokens[as_ as usize].is_keyword("AS")
                        && TEMPORAL_TYPES.contains(self.tokens[type_ as usize].upper().as_str())
                    {
                        Some(self.tokens[type_ as usize].upper())
                    } else {
                        None
                    },
                );
            }
            return Ok(
                if unquoted && TEMPORAL_FUNCTIONS.contains(first.upper().as_str()) {
                    Some(temporal_function_type(&first.upper()))
                } else {
                    None
                },
            );
        }
        let mut path: Vec<String> = vec![];
        for i in start..=end {
            let t = &self.tokens[i as usize];
            if t.kind == Kind::Ident || t.kind == Kind::Qident {
                path.push(t.identifier_text().to_string());
            }
        }
        let select = self.containing_select(start)?;
        if select >= 0
            && path.len() == 1
            && self.select_aliases_visible(select, start)?
            && self.renamed_by_select_list(select, &path[0])
        {
            return Ok(None);
        }
        let field = if select < 0 {
            self.dml_column_field(&path)?
        } else {
            self.source_column_field(select, &path)?
        };
        Ok(field.and_then(|f| {
            let t = f.type_.as_deref()?;
            (f.mode.as_deref() != Some("REPEATED") && TEMPORAL_TYPES.contains(t))
                .then(|| t.to_string())
        }))
    }

    pub(crate) fn containing_select(&mut self, position: i32) -> Res<i32> {
        let mut depth = self.parenthesis_depth(position)?;
        while depth >= 0 {
            let select = self.preceding_select(position, depth)?;
            if select >= 0 && !self.leaves_depth(select, position, depth)? {
                return Ok(select);
            }
            depth -= 1;
        }
        Ok(-1)
    }

    pub(crate) fn select_aliases_visible(&mut self, select: i32, position: i32) -> Res<bool> {
        let depth = self.parenthesis_depth(select)?;
        let mut i = position - 1;
        while i > select {
            let token = self.tokens[i as usize].clone();
            if self.parenthesis_depth(i)? != depth || token.kind != Kind::Ident {
                i -= 1;
                continue;
            }
            if matches!(
                token.upper().as_str(),
                "GROUP" | "HAVING" | "QUALIFY" | "ORDER"
            ) {
                return Ok(true);
            }
            if matches!(token.upper().as_str(), "WHERE" | "ON" | "FROM") {
                return Ok(false);
            }
            i -= 1;
        }
        Ok(false)
    }
}

pub(crate) fn is_comparison(token: &Tok) -> bool {
    token.kind == Kind::Punct && COMPARISON_OPERATORS.contains(token.text.as_str())
}

pub(crate) fn temporal_function_type(function: &str) -> String {
    if function == "DATE_TRUNC" {
        return UNKNOWN_TEMPORAL.to_string();
    }
    let name = if let Some(rest) = function.strip_prefix("CURRENT_") {
        rest
    } else if let Some(rest) = function.strip_prefix("PARSE_") {
        rest
    } else {
        function
    };
    if name.starts_with("TIMESTAMP") {
        return "TIMESTAMP".to_string();
    }
    if name.starts_with("DATETIME") {
        "DATETIME"
    } else {
        "DATE"
    }
    .to_string()
}

impl<'a> Translator<'a> {
    pub(crate) fn renamed_by_select_list(&mut self, select: i32, name: &str) -> bool {
        let Some(items) = self.select_items(select) else {
            return true;
        };
        for item in &items {
            let output = if self.expands_star(item) {
                None
            } else {
                self.output_name_text(item[0], item[1])
            };
            match &output {
                Some(o) if equals_ignore_case(o, name) => {}
                _ => continue,
            }
            let as_ = self.top_level_as(item[0], item[1]);
            let expression = self.significant_2(item[0], if as_ < 0 { item[1] } else { as_ });
            let last = expression.last().cloned();
            let column = (expression.len() == 1
                || expression.len() == 3 && expression[1].is_punct("."))
                && last.as_ref().is_some_and(|l| {
                    (l.kind == Kind::Ident || l.kind == Kind::Qident)
                        && equals_ignore_case(l.identifier_text(), name)
                });
            if !column {
                return true;
            }
        }
        false
    }

    pub(crate) fn source_column_field(
        &mut self,
        select: i32,
        path: &[String],
    ) -> Res<Option<TableFieldSchema>> {
        let depth = self.parenthesis_depth(select)?;
        let mut i = select + 1;
        while i < self.tokens.len() as i32 {
            let d = self.parenthesis_depth(i)?;
            if d < depth
                || d == depth
                    && (self.tokens[i as usize].is_keyword("UNION")
                        || self.tokens[i as usize].is_keyword("INTERSECT")
                        || self.tokens[i as usize].is_keyword("EXCEPT"))
            {
                break;
            }
            if d != depth || !self.is_from_clause(i) {
                i += 1;
                continue;
            }
            let sources = self.projection_sources(i, depth)?;
            return self.sources_column_field(&sources, path);
        }
        Ok(None)
    }

    pub(crate) fn temporary_source_table(&mut self, start: i32) -> Option<TableRef> {
        let size = self.tokens.len() as i32;
        let mut segments: Vec<String> = vec![];
        let mut current = start;
        while current < size {
            let name = self.tokens[current as usize].clone();
            if name.kind == Kind::Qident {
                segments.extend(name.val().split('.').map(str::to_string));
            } else if name.kind == Kind::Ident {
                segments.push(name.identifier_text().to_string());
            } else {
                break;
            }
            let dot = self.next_significant(current + 1, size);
            let next = if dot < 0 {
                -1
            } else {
                self.next_significant(dot + 1, size)
            };
            if dot < 0
                || !self.tokens[dot as usize].is_punct(".")
                || next < 0
                || self.tokens[next as usize].kind != Kind::Ident
                    && self.tokens[next as usize].kind != Kind::Qident
            {
                break;
            }
            current = next;
        }
        if segments.len() == 1
            && self.temporary_tables.contains(&segments[0])
            && !self.cte_visible_at(&segments[0], start)
        {
            return Some(TableRef {
                dataset_id: TEMPORARY_TABLE_DATASET.to_string(),
                table_id: segments[0].clone(),
            });
        }
        if segments.len() == 2
            && equals_ignore_case(&segments[0], "_SESSION")
            && self.temporary_tables.contains(&segments[1])
        {
            return Some(TableRef {
                dataset_id: TEMPORARY_TABLE_DATASET.to_string(),
                table_id: segments[1].clone(),
            });
        }
        None
    }

    pub(crate) fn sources_column_field(
        &mut self,
        sources: &[ProjectionSource],
        path: &[String],
    ) -> Res<Option<TableFieldSchema>> {
        let qualified = path.len() > 1
            && sources.iter().any(|s| {
                s.alias
                    .as_deref()
                    .is_some_and(|a| equals_ignore_case(a, &path[0]))
            });
        let column_path = if qualified { &path[1..] } else { path };
        let mut found: Option<TableFieldSchema> = None;
        for source in sources {
            let temporary = if source.direct_table {
                None
            } else {
                self.temporary_source_table(source.start_token)
            };
            if qualified
                && !source
                    .alias
                    .as_deref()
                    .is_some_and(|a| equals_ignore_case(a, &path[0]))
                || !source.direct_table && temporary.is_none()
            {
                continue;
            }
            let ref_ = match temporary {
                Some(t) => Some(t),
                None => self.projection_source_table(source.start_token)?,
            };
            let mut fields: Option<Vec<TableFieldSchema>> = match &ref_ {
                None => None,
                Some(r) => (self.fields_of)(r),
            };
            let mut matching: Option<TableFieldSchema> = None;
            for segment in column_path {
                matching = None;
                for field in fields.as_deref().unwrap_or(&[]) {
                    if equals_ignore_case(field.name.as_deref().expect("field name"), segment) {
                        matching = Some(field.clone());
                        break;
                    }
                }
                fields = matching.as_ref().and_then(|m| m.fields.clone());
            }
            if let Some(m) = matching {
                if let Some(f) = &found
                    && !(f.type_ == m.type_
                        && (f.mode.as_deref() == Some("REPEATED"))
                            == (m.mode.as_deref() == Some("REPEATED")))
                {
                    return Ok(None);
                }
                found = Some(m);
            }
        }
        Ok(found)
    }

    pub(crate) fn dml_column_field(&mut self, path: &[String]) -> Res<Option<TableFieldSchema>> {
        let size = self.tokens.len() as i32;
        let verb = self.next_significant(0, size);
        if verb < 0 || self.tokens[verb as usize].kind != Kind::Ident {
            return Ok(None);
        }
        let statement = self.tokens[verb as usize].upper();
        if !matches!(statement.as_str(), "UPDATE" | "DELETE" | "MERGE") {
            return Ok(None);
        }
        let mut sources: Vec<ProjectionSource> = vec![];
        let mut target = self.next_significant(verb + 1, size);
        if target >= 0
            && (self.tokens[target as usize].is_keyword("FROM")
                || self.tokens[target as usize].is_keyword("INTO"))
        {
            target = self.next_significant(target + 1, size);
        }
        self.add_dml_source(target, &mut sources)?;
        let mut i = target + 1;
        while target >= 0 && i < size {
            if self.parenthesis_depth(i)? != 0 {
                i += 1;
                continue;
            }
            if statement == "UPDATE" && self.tokens[i as usize].is_keyword("FROM") {
                sources.extend(self.projection_sources(i, 0)?);
                break;
            }
            if statement == "MERGE" && self.tokens[i as usize].is_keyword("USING") {
                let s = self.next_significant(i + 1, size);
                self.add_dml_source(s, &mut sources)?;
                break;
            }
            i += 1;
        }
        self.sources_column_field(&sources, path)
    }

    pub(crate) fn add_dml_source(
        &mut self,
        start: i32,
        sources: &mut Vec<ProjectionSource>,
    ) -> Res<()> {
        let source = if start < 0 {
            None
        } else {
            self.parse_projection_source(start)?
        };
        let Some(mut source) = source else {
            return Ok(());
        };
        if source
            .alias
            .as_deref()
            .is_some_and(|a| equals_ignore_case(a, "SET"))
        {
            let ref_ = self.projection_source_table(start)?;
            source = ProjectionSource {
                alias: ref_.map(|r| r.table_id),
                ..source
            };
        }
        sources.push(source);
        Ok(())
    }

    pub(crate) fn bind_positional_parameters(&mut self) -> Res<()> {
        for i in 0..self.tokens.len() {
            let token = self.tokens[i].clone();
            if token.kind == Kind::PositionalParam {
                self.tokens[i] = Token::new(
                    token.kind,
                    token.text.clone(),
                    Some(self.parameters.next_positional()?),
                );
            }
        }
        Ok(())
    }

    pub(crate) fn rewrite_typed_array_literals(&mut self) -> Res<()> {
        let mut i: i32 = 0;
        while i < self.tokens.len() as i32 {
            if !self.tokens[i as usize].is_keyword("ARRAY") {
                i += 1;
                continue;
            }
            let open_angle = self.next_significant(i + 1, self.tokens.len() as i32);
            if open_angle < 0 || !self.tokens[open_angle as usize].is_punct("<") {
                i += 1;
                continue;
            }
            let close_angle = self.matching_type_angle(open_angle);
            if close_angle < 0 {
                i += 1;
                continue;
            }
            let open_bracket = self.next_significant(close_angle + 1, self.tokens.len() as i32);
            if open_bracket < 0 || !self.tokens[open_bracket as usize].is_punct("[") {
                i += 1;
                continue;
            }
            let close_bracket = self.matching_bracket(open_bracket);
            if close_bracket < 0 {
                i += 1;
                continue;
            }
            let type_: Vec<Tok> = self.tokens[i as usize..=close_angle as usize]
                .iter()
                .filter(|t| t.kind != Kind::Space)
                .cloned()
                .collect();
            let translated_type = translate_type(&type_)?;
            self.tokens.drain(i as usize..open_bracket as usize);
            self.tokens.insert(
                i as usize,
                Token::new(Kind::Ident, "CAST", Some("CAST".to_string())),
            );
            self.tokens
                .insert(i as usize + 1, Token::new(Kind::Punct, "(", None));
            let cast_end = self.matching_bracket(i + 2) + 1;
            self.tokens.insert(
                cast_end as usize,
                Token::raw(format!(" AS {translated_type}")),
            );
            self.tokens
                .insert(cast_end as usize + 1, Token::new(Kind::Punct, ")", None));
            i += 1;
        }
        Ok(())
    }

    pub(crate) fn rewrite_typed_struct_constructors(&mut self) -> Res<()> {
        let mut i = self.tokens.len() as i32 - 1;
        while i >= 0 {
            if !self.tokens[i as usize].is_keyword("STRUCT") {
                i -= 1;
                continue;
            }
            let open_angle = self.next_significant(i + 1, self.tokens.len() as i32);
            if open_angle < 0 || !self.tokens[open_angle as usize].is_punct("<") {
                i -= 1;
                continue;
            }
            let close_angle = self.matching_type_angle(open_angle);
            let open = if close_angle < 0 {
                -1
            } else {
                self.next_significant(close_angle + 1, self.tokens.len() as i32)
            };
            if open < 0 || !self.tokens[open as usize].is_punct("(") {
                i -= 1;
                continue;
            }
            let close = self.matching_paren(open)?;
            let mut types = self.top_level_items(open_angle + 1, close_angle, true);
            let mut extra = 1;
            while extra < jlen(&self.tokens[close_angle as usize].text) && !types.is_empty() {
                types
                    .last_mut()
                    .expect("types")
                    .push(Token::new(Kind::Punct, ">", None));
                extra += 1;
            }
            let mut values = self.top_level_items(open + 1, close, false);
            if values.len() > 1 && values.iter().any(Vec::is_empty) {
                let trailing = values.iter().position(Vec::is_empty) == Some(values.len() - 1);
                return Err(invalid_query(format!(
                    "Syntax error: Unexpected \"{}\"",
                    if trailing { ")" } else { "," }
                )));
            }
            values.retain(|v| !v.is_empty());
            if types.is_empty() {
                i -= 1;
                continue;
            }
            if types.len() != values.len() {
                return Err(invalid_query(format!(
                    "STRUCT type has {} fields but constructor call has {} fields",
                    types.len(),
                    values.len()
                )));
            }
            let mut names: IndexSet<String> = IndexSet::new();
            let mut literal: Vec<Tok> = Lexer::new("{").tokenize()?;
            for k in 0..types.len() {
                let type_ = &types[k];
                let named = type_.len() >= 2
                    && (type_[0].kind == Kind::Ident || type_[0].kind == Kind::Qident)
                    && !type_[1].is_punct("<")
                    && !type_[1].is_punct("(");
                let name = if named && names.insert(type_[0].identifier_text().to_lowercase()) {
                    type_[0].identifier_text().to_string()
                } else {
                    format!("_field_{}", k + 1)
                };
                if k > 0 {
                    literal.extend(Lexer::new(", ").tokenize()?);
                }
                let field_type: &[Tok] = if named { &type_[1..] } else { type_ };
                literal.extend(
                    Lexer::new(&format!("{}: CAST(", crate::bq::meta::quote_literal(&name)))
                        .tokenize()?,
                );
                literal.extend(values[k].iter().cloned());
                if field_type.iter().any(|t| t.is_keyword("STRUCT")) {
                    literal.extend(Lexer::new(" AS").tokenize()?);
                    for token in field_type {
                        literal.extend(Lexer::new(" ").tokenize()?);
                        literal.push(token.clone());
                    }
                } else {
                    literal.push(Token::raw(format!(" AS {}", translate_type(field_type)?)));
                }
                literal.extend(Lexer::new(")").tokenize()?);
            }
            literal.extend(Lexer::new("}").tokenize()?);
            self.tokens.splice(i as usize..=close as usize, literal);
            i -= 1;
        }
        Ok(())
    }
}

pub(crate) static SUBSELECT_PREFIX_KEYWORDS: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| {
        IndexSet::from([
            "SELECT",
            "AS",
            "WITH",
            "FROM",
            "WHERE",
            "ON",
            "AND",
            "OR",
            "NOT",
            "BY",
            "THEN",
            "ELSE",
            "WHEN",
            "UNION",
            "INTERSECT",
            "EXCEPT",
            "SET",
            "VALUES",
            "RETURNING",
            "LATERAL",
            "DISTINCT",
            "ALL",
        ])
    });

impl<'a> Translator<'a> {
    pub(crate) fn top_level_items(&mut self, start: i32, end: i32, types: bool) -> Vec<Vec<Tok>> {
        let mut items: Vec<Vec<Tok>> = vec![];
        let mut item: Vec<Tok> = vec![];
        let mut nesting = 0;
        for i in start..end {
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(")
                || token.is_punct("[")
                || token.is_punct("{")
                || types && token.is_punct("<")
            {
                nesting += 1;
            } else if token.is_punct(")") || token.is_punct("]") || token.is_punct("}") {
                nesting -= 1;
            } else if types
                && token.kind == Kind::Punct
                && !token.text.is_empty()
                && token.text.chars().all(|c| c == '>')
            {
                nesting -= jlen(&token.text);
            } else if nesting == 0 && token.is_punct(",") {
                items.push(std::mem::take(&mut item));
                continue;
            }
            if !types || token.kind != Kind::Space {
                item.push(token);
            }
        }
        items.push(item);
        for each in &mut items {
            while each.first().is_some_and(|t| t.kind == Kind::Space) {
                each.remove(0);
            }
            while each.last().is_some_and(|t| t.kind == Kind::Space) {
                each.pop();
            }
        }
        if types {
            items.retain(|v| !v.is_empty());
        }
        items
    }

    pub(crate) fn rewrite_select_as_struct(&mut self) -> Res<()> {
        let mut select = self.tokens.len() as i32 - 1;
        while select >= 0 {
            let sel = select;
            select -= 1;
            if !self.tokens[sel as usize].is_keyword("SELECT") {
                continue;
            }
            let mut marker = self.next_significant(sel + 1, self.tokens.len() as i32);
            let mut modifier = String::new();
            while marker >= 0
                && (self.tokens[marker as usize].is_keyword("DISTINCT")
                    || self.tokens[marker as usize].is_keyword("ALL"))
            {
                modifier = format!(" {}", self.tokens[marker as usize].upper());
                marker = self.next_significant(marker + 1, self.tokens.len() as i32);
            }
            if marker < 0 || !self.tokens[marker as usize].is_keyword("AS") {
                continue;
            }
            let struct_ = self.next_significant(marker + 1, self.tokens.len() as i32);
            if struct_ < 0 || !self.tokens[struct_ as usize].is_keyword("STRUCT") {
                continue;
            }

            let list_start = struct_ + 1;
            let mut list_end = self.select_struct_list_end(list_start);
            let items = self.select_struct_items(list_start, list_end);
            if items.is_empty() {
                continue;
            }
            if self.query_result && self.is_outermost_query_select(sel) {
                self.name_anonymous_struct_fields(&items)?;
                let mut end = struct_ + 1;
                if end < self.tokens.len() as i32 && self.tokens[end as usize].kind == Kind::Space {
                    end += 1;
                }
                self.tokens.drain(marker as usize..end as usize);
                continue;
            }
            let depth = self.parenthesis_depth(sel)?;
            if self.struct_projection_has_alias_clause(list_end, depth)? {
                self.name_anonymous_struct_fields(&items)?;
                list_end = self.select_struct_list_end(list_start);
                self.wrap_struct_projection(sel, marker, struct_, list_end)?;
                select = self.tokens.len() as i32 - 1;
                continue;
            }
            if items.len() == 1 && is_star_projection(&self.significant_2(items[0][0], items[0][1]))
            {
                let item_start = items[0][0];
                let item_end = items[0][1];
                let indexed = self.indexed_struct_wildcard_expression(item_start, item_end)?;
                let scalar_open = self.enclosing_parenthesis(sel);
                let scalar_close = if scalar_open < 0 {
                    -1
                } else {
                    self.matching_paren(scalar_open)?
                };
                let caller = if scalar_open < 0 {
                    -1
                } else {
                    self.significant_before(scalar_open)
                };
                let array_constructor =
                    caller >= 0 && self.tokens[caller as usize].is_keyword("ARRAY");
                if indexed.is_none()
                    && scalar_open >= 0
                    && (array_constructor || self.is_subquery_parenthesis(scalar_open))
                    && self.next_significant(scalar_open + 1, self.tokens.len() as i32) == sel
                    && list_end == scalar_close
                    && self.has_bare_struct_source_star(item_start, item_end)
                {
                    let correlated_source =
                        self.correlated_struct_projection_source(item_start, item_end)?;
                    let star = self.render_select_as_struct_star_3(
                        item_start,
                        item_end,
                        correlated_source.as_ref(),
                    )?;
                    let projection = format!("struct_pack(*COLUMNS({star}))");
                    let start = if array_constructor {
                        caller
                    } else {
                        scalar_open
                    };
                    self.tokens.drain(start as usize..=scalar_close as usize);
                    self.tokens.insert(
                        start as usize,
                        Token::raw(if array_constructor {
                            format!("[{projection}]")
                        } else {
                            projection
                        }),
                    );
                    select = self.tokens.len() as i32 - 1;
                    continue;
                }
                let projection = if let Some(indexed) = indexed {
                    format!(
                        "(SELECT struct_pack(*COLUMNS(*)) FROM (SELECT unnest([{indexed}], max_depth := 2)) AS \"_floci_indexed_struct\")"
                    )
                } else {
                    let correlated_source =
                        self.correlated_struct_projection_source(item_start, item_end)?;
                    let dotted = self.dotted_struct_star_projection(
                        item_start,
                        item_end,
                        correlated_source.as_ref(),
                    )?;
                    if let Some(dotted) = dotted {
                        dotted
                    } else {
                        let star = self.render_select_as_struct_star_3(
                            item_start,
                            item_end,
                            correlated_source.as_ref(),
                        )?;
                        format!("struct_pack(*COLUMNS({star}))")
                    }
                };
                let clause_follows = list_end < self.tokens.len() as i32
                    && self.tokens[list_end as usize].kind == Kind::Ident;
                self.tokens.drain(sel as usize..list_end as usize);
                let suffix = if clause_follows { " " } else { "" };
                self.replace_select_head(sel, &modifier, &format!("{projection}{suffix}"));
                select = self.tokens.len() as i32 - 1;
                continue;
            }
            let mut mixed_stars = false;
            for item in &items {
                if is_star_projection(&self.significant_2(item[0], item[1])) {
                    mixed_stars = true;
                    break;
                }
            }
            if mixed_stars {
                self.wrap_struct_projection(sel, marker, struct_, list_end)?;
                select = self.tokens.len() as i32 - 1;
                continue;
            }
            let mut replacement = String::from("{");
            for (n, item) in items.iter().enumerate() {
                let significant = self.significant_2(item[0], item[1]);
                if significant.is_empty() {
                    continue;
                }
                if n > 0 {
                    replacement.push_str(", ");
                }
                let as_ = self.top_level_as(item[0], item[1]);
                let name;
                let expression;
                if as_ >= 0 {
                    name = self.significant_2(as_ + 1, item[1])[0]
                        .identifier_text()
                        .to_string();
                    expression = jtrim(&self.render(item[0], as_)?).to_string();
                } else {
                    let implicit_alias = self.implicit_select_alias(item[0], item[1]);
                    if implicit_alias >= 0 {
                        name = self.tokens[implicit_alias as usize]
                            .identifier_text()
                            .to_string();
                        expression = jtrim(&self.render(item[0], implicit_alias)?).to_string();
                    } else {
                        name = if is_path(&significant) {
                            significant
                                .last()
                                .expect("significant")
                                .identifier_text()
                                .to_string()
                        } else {
                            format!("_field_{}", n + 1)
                        };
                        expression = jtrim(&self.render(item[0], item[1])?).to_string();
                    }
                }
                replacement.push_str(&crate::bq::meta::quote_literal(&name));
                replacement.push_str(": ");
                replacement.push_str(&expression);
            }
            replacement.push('}');
            if list_end < self.tokens.len() as i32
                && self.tokens[list_end as usize].kind == Kind::Ident
            {
                replacement.push(' ');
            }
            self.tokens.drain(sel as usize..list_end as usize);
            self.replace_select_head(sel, &modifier, &replacement);
            select = self.tokens.len() as i32 - 1;
        }
        Ok(())
    }

    pub(crate) fn is_outermost_query_select(&mut self, select: i32) -> bool {
        let mut open = self.enclosing_parenthesis(select);
        while open >= 0 {
            let before = self.previous_significant(open - 1);
            if before >= 0
                && !self.tokens[before as usize].is_punct("(")
                && !self.opens_set_operation_branch(before)
            {
                return false;
            }
            open = self.enclosing_parenthesis(open);
        }
        true
    }

    pub(crate) fn opens_set_operation_branch(&mut self, keyword: i32) -> bool {
        let token = self.tokens[keyword as usize].clone();
        if token.is_keyword("ALL") || token.is_keyword("DISTINCT") {
            let operator = self.previous_significant(keyword - 1);
            return operator >= 0 && self.opens_set_operation_branch(operator);
        }
        token.is_keyword("UNION") || token.is_keyword("INTERSECT") || token.is_keyword("EXCEPT")
    }

    pub(crate) fn enclosing_parenthesis(&mut self, index: i32) -> i32 {
        let mut depth = 0;
        let mut k = index - 1;
        while k >= 0 {
            if self.tokens[k as usize].is_punct(")") {
                depth += 1;
            } else if self.tokens[k as usize].is_punct("(") {
                if depth == 0 {
                    return k;
                }
                depth -= 1;
            }
            k -= 1;
        }
        -1
    }

    pub(crate) fn struct_projection_has_alias_clause(
        &mut self,
        start: i32,
        depth: i32,
    ) -> Res<bool> {
        let end = self.struct_query_end(start, depth)?;
        for i in start..end {
            let token = self.tokens[i as usize].clone();
            if self.parenthesis_depth(i)? == depth
                && (token.is_keyword("GROUP")
                    || token.is_keyword("HAVING")
                    || token.is_keyword("QUALIFY")
                    || token.is_keyword("ORDER"))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn name_anonymous_struct_fields(&mut self, items: &[Vec<i32>]) -> Res<()> {
        for n in (0..items.len()).rev() {
            let item = &items[n];
            if !self.needs_generated_name(item[0], item[1]) {
                continue;
            }
            let mut end = item[1];
            while self.tokens[(end - 1) as usize].kind == Kind::Space {
                end -= 1;
            }
            let added = Lexer::new(&format!(" AS `_field_{}`", n + 1)).tokenize()?;
            self.tokens.splice(end as usize..end as usize, added);
        }
        Ok(())
    }

    pub(crate) fn replace_select_head(&mut self, select: i32, modifier: &str, projection: &str) {
        self.tokens.insert(
            select as usize,
            Token::raw_select_head(format!("SELECT{modifier} {projection}")),
        );
    }

    pub(crate) fn wrap_struct_projection(
        &mut self,
        select: i32,
        marker: i32,
        struct_: i32,
        list_end: i32,
    ) -> Res<()> {
        let depth = self.parenthesis_depth(select)?;
        let query_end = self.struct_query_end(list_end, depth)?;
        let suffix = Lexer::new(") AS _floci_struct_row ").tokenize()?;
        self.tokens
            .splice(query_end as usize..query_end as usize, suffix);
        self.tokens.drain(marker as usize..=struct_ as usize);
        let mut prefix = Lexer::new("SELECT ").tokenize()?;
        prefix.push(Token::raw("struct_pack(*COLUMNS(_floci_struct_row.*))"));
        prefix.extend(Lexer::new(" FROM (").tokenize()?);
        self.tokens.splice(select as usize..select as usize, prefix);
        Ok(())
    }

    pub(crate) fn struct_query_end(&mut self, start: i32, depth: i32) -> Res<i32> {
        for i in start..self.tokens.len() as i32 {
            let current_depth = self.parenthesis_depth(i)?;
            let token = &self.tokens[i as usize];
            if current_depth < depth
                || current_depth == depth
                    && (token.is_punct(")")
                        || token.is_keyword("UNION")
                        || token.is_keyword("INTERSECT")
                        || token.is_keyword("EXCEPT"))
            {
                return Ok(i);
            }
        }
        Ok(self.tokens.len() as i32)
    }

    pub(crate) fn is_subquery_parenthesis(&mut self, open: i32) -> bool {
        let before = self.significant_before(open);
        if before < 0 {
            return true;
        }
        let token = &self.tokens[before as usize];
        token.kind != Kind::Ident && token.kind != Kind::Qident
            || SUBSELECT_PREFIX_KEYWORDS.contains(token.upper().as_str())
    }

    pub(crate) fn has_bare_struct_source_star(&mut self, start: i32, end: i32) -> bool {
        self.bare_struct_source_token(start, end) >= 0
    }

    pub(crate) fn bare_struct_source_token(&mut self, start: i32, end: i32) -> i32 {
        for star in start..end {
            if !self.tokens[star as usize].is_punct("*") {
                continue;
            }
            let dot = self.significant_before(star);
            let source = if dot < 0 {
                -1
            } else {
                self.significant_before(dot)
            };
            let before_source = if source < 0 {
                -1
            } else {
                self.significant_before(source)
            };
            if dot >= 0
                && self.tokens[dot as usize].is_punct(".")
                && source >= 0
                && (self.tokens[source as usize].kind == Kind::Ident
                    || self.tokens[source as usize].kind == Kind::Qident)
                && (before_source < 0 || !self.tokens[before_source as usize].is_punct("."))
            {
                return source;
            }
            return -1;
        }
        -1
    }
}

impl<'a> Translator<'a> {
    pub(crate) fn correlated_struct_projection_source(
        &mut self,
        start: i32,
        end: i32,
    ) -> Res<Option<ProjectionSource>> {
        let source_token = self.bare_struct_source_token(start, end);
        if source_token < 0 {
            return Ok(None);
        }
        let source_name = self.tokens[source_token as usize]
            .identifier_text()
            .to_string();
        for select in self.enclosing_selects(start) {
            let depth = self.parenthesis_depth(select)?;
            let mut from = -1;
            for i in select + 1..self.tokens.len() as i32 {
                if self.parenthesis_depth(i)? < depth {
                    break;
                }
                if self.parenthesis_depth(i)? == depth && self.is_from_clause(i) {
                    from = i;
                    break;
                }
            }
            if from < 0 {
                continue;
            }
            for source in self.projection_sources(from, depth)? {
                if source
                    .alias
                    .as_deref()
                    .is_some_and(|a| equals_ignore_case(a, &source_name))
                {
                    return Ok(Some(source));
                }
            }
        }
        Ok(None)
    }

    pub(crate) fn enclosing_selects(&mut self, index: i32) -> Vec<i32> {
        let mut selects = vec![];
        let mut position = index;
        while position >= 0 {
            let select = self.select_in_scope_before(position);
            if select >= 0 {
                selects.push(select);
            }
            position = self.enclosing_parenthesis(if select >= 0 { select } else { position });
        }
        selects
    }

    pub(crate) fn select_in_scope_before(&mut self, index: i32) -> i32 {
        let mut skip = 0;
        let mut i = index - 1;
        while i >= 0 {
            let token = &self.tokens[i as usize];
            if token.is_punct(")") {
                skip += 1;
            } else if token.is_punct("(") {
                if skip == 0 {
                    return -1;
                }
                skip -= 1;
            } else if skip == 0 && token.is_keyword("SELECT") {
                return i;
            }
            i -= 1;
        }
        -1
    }

    pub(crate) fn render_select_as_struct_star_2(&mut self, start: i32, end: i32) -> Res<String> {
        self.render_select_as_struct_star_3(start, end, None)
    }

    pub(crate) fn render_select_as_struct_star_3(
        &mut self,
        start: i32,
        end: i32,
        correlated_source: Option<&ProjectionSource>,
    ) -> Res<String> {
        let mut star = start;
        while star < end && !self.tokens[star as usize].is_punct("*") {
            star += 1;
        }
        let except = self.next_significant(star + 1, end);
        if star >= end {
            return Ok(jtrim(&self.render(start, end)?).to_string());
        }
        if except < 0
            || !self.tokens[except as usize].is_keyword("EXCEPT")
            || !self.next_significant_is(except + 1, end, "(")
        {
            let mut hidden = self.present_star_hidden_columns(star)?;
            if let Some(source) = correlated_source {
                hidden.extend(self.present_source_hidden_columns(source)?);
            }
            let wildcard = match correlated_source {
                Some(source) => source.wildcard_table,
                None => self
                    .projection_sources_for_star(star)?
                    .iter()
                    .any(|s| s.wildcard_table),
            };
            let distinct: IndexSet<&String> = hidden
                .iter()
                .filter(|name| name.as_str() != "_TABLE_SUFFIX" || wildcard)
                .collect();
            let exclusion = distinct
                .into_iter()
                .map(|name| crate::bq::meta::quote_ident(name))
                .collect::<Vec<_>>()
                .join(", ");
            let mut rendered = format!("{}*", self.render(start, star)?);
            if !exclusion.is_empty() {
                rendered.push_str(&format!(" EXCLUDE ({exclusion})"));
            }
            return Ok(jtrim(&format!("{rendered}{}", self.render(star + 1, end)?)).to_string());
        }
        let open = self.next_significant(except + 1, end);
        let close = self.matching_paren(open)?;
        let rendered = format!(
            "{}*{}{}",
            self.render(start, star)?,
            self.star_exclusion_list_4(star, open, close, correlated_source)?,
            self.render(close + 1, end)?
        );
        Ok(jtrim(&rendered).to_string())
    }

    pub(crate) fn indexed_struct_wildcard_expression(
        &mut self,
        start: i32,
        end: i32,
    ) -> Res<Option<String>> {
        let star = self.previous_significant(end - 1);
        let dot = if star < 0 {
            -1
        } else {
            self.previous_significant(star - 1)
        };
        let expression_end = if dot < 0 {
            -1
        } else {
            self.previous_significant(dot - 1)
        };
        if star < 0
            || !self.tokens[star as usize].is_punct("*")
            || dot < start
            || !self.tokens[dot as usize].is_punct(".")
            || expression_end < start
            || !self.is_indexed_struct_wildcard_expression(expression_end)?
        {
            return Ok(None);
        }
        Ok(Some(jtrim(&self.render(start, dot)?).to_string()))
    }

    pub(crate) fn is_indexed_struct_wildcard_expression(
        &mut self,
        expression_end: i32,
    ) -> Res<bool> {
        if self.tokens[expression_end as usize].is_punct("]") {
            return Ok(self.matching_bracket_before(expression_end) >= 0);
        }
        if self.tokens[expression_end as usize].is_punct(")") {
            let open_paren = self.matching_open(expression_end, "(", ")")?;
            return Ok(jtrim(&self.render(open_paren, expression_end + 1)?)
                .starts_with(&format!("({INDEXED_AGGREGATE_PREFIX}")));
        }
        Ok(self.tokens[expression_end as usize].kind == Kind::Raw)
    }

    pub(crate) fn rewrite_indexed_struct_wildcards(&mut self) -> Res<()> {
        let mut dot = self.tokens.len() as i32 - 1;
        while dot >= 0 {
            let d = dot;
            dot -= 1;
            if !self.tokens[d as usize].is_punct(".") {
                continue;
            }
            let star = self.next_significant(d + 1, self.tokens.len() as i32);
            let expression_end = self.previous_significant(d - 1);
            if star < 0 || !self.tokens[star as usize].is_punct("*") || expression_end < 0 {
                continue;
            }
            
            let expression_start = if self.tokens[expression_end as usize].is_punct("]") {
                let open_bracket = self.matching_bracket_before(expression_end);
                if open_bracket < 0 {
                    continue;
                }
                self.projection_expression_start(open_bracket)
            } else if self.tokens[expression_end as usize].is_punct(")") {
                let open_paren = self.matching_open(expression_end, "(", ")")?;
                if !jtrim(&self.render(open_paren, expression_end + 1)?)
                    .starts_with(&format!("({INDEXED_AGGREGATE_PREFIX}"))
                {
                    continue;
                }
                open_paren
            } else if self.tokens[expression_end as usize].kind == Kind::Raw {
                expression_end
            } else {
                continue;
            };
            let clause = self.next_significant(star + 1, self.tokens.len() as i32);
            if clause >= 0
                && (self.tokens[clause as usize].is_keyword("EXCEPT")
                    || self.tokens[clause as usize].is_keyword("REPLACE"))
            {
                continue;
            }
            let indexed = jtrim(&self.render(expression_start, expression_end + 1)?).to_string();
            self.tokens.drain(expression_start as usize..=star as usize);
            self.tokens.insert(
                expression_start as usize,
                Token::raw(format!(" unnest([{indexed}], max_depth := 2)")),
            );
            dot = expression_start - 1;
        }
        Ok(())
    }

    pub(crate) fn matching_bracket_before(&mut self, close: i32) -> i32 {
        let mut depth = 0;
        let mut i = close;
        while i >= 0 {
            if self.tokens[i as usize].is_punct("]") {
                depth += 1;
            } else if self.tokens[i as usize].is_punct("[") {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            i -= 1;
        }
        -1
    }

    pub(crate) fn projection_expression_start(&mut self, open_bracket: i32) -> i32 {
        let mut parens = 0;
        let mut brackets = 0;
        let mut i = open_bracket - 1;
        while i >= 0 {
            let t = &self.tokens[i as usize];
            if t.is_punct(")") {
                parens += 1;
            } else if t.is_punct("(") && parens > 0 {
                parens -= 1;
            } else if t.is_punct("]") {
                brackets += 1;
            } else if t.is_punct("[") && brackets > 0 {
                brackets -= 1;
            } else if parens == 0 && brackets == 0 && (t.is_punct(",") || t.is_keyword("SELECT")) {
                return i + 1;
            }
            i -= 1;
        }
        0
    }

    pub(crate) fn implicit_select_alias(&mut self, start: i32, end: i32) -> i32 {
        let item = self.significant_2(start, end);
        if !ends_with_implicit_alias(&item) {
            return -1;
        }
        let mut i = end - 1;
        while i >= start {
            if self.tokens[i as usize].kind != Kind::Space {
                return i;
            }
            i -= 1;
        }
        -1
    }

    pub(crate) fn select_struct_list_end(&mut self, start: i32) -> i32 {
        let mut parens = 0;
        let mut brackets = 0;
        let mut angles = 0;
        for i in start..self.tokens.len() as i32 {
            let t = self.tokens[i as usize].clone();
            if t.is_punct("(") {
                parens += 1;
            } else if t.is_punct(")") {
                if parens == 0 && brackets == 0 && angles == 0 {
                    return i;
                }
                parens -= 1;
            } else if t.is_punct("[") {
                brackets += 1;
            } else if t.is_punct("]") {
                brackets -= 1;
            } else if t.is_punct("<") && self.opens_type_arguments(i, angles) {
                angles += 1;
            } else if angles > 0 && (t.is_punct(">") || t.is_punct(">>")) {
                angles = 0.max(angles - if t.is_punct(">>") { 2 } else { 1 });
            } else if parens == 0
                && brackets == 0
                && angles == 0
                && t.kind == Kind::Ident
                && (self.is_from_clause(i) || CLAUSE_END_KEYWORDS.contains(t.upper().as_str()))
                && !(t.is_keyword("EXCEPT") && self.follows_star(i))
            {
                return i;
            }
        }
        self.tokens.len() as i32
    }

    pub(crate) fn opens_type_arguments(&mut self, index: i32, angles: i32) -> bool {
        if angles > 0 {
            return true;
        }
        let previous = self.previous_significant(index - 1);
        if previous < 0 {
            return false;
        }
        let previous_token = self.tokens[previous as usize].clone();
        if previous_token.kind != Kind::Ident {
            return false;
        }
        let before_previous = self.previous_significant(previous - 1);
        if before_previous >= 0 && self.tokens[before_previous as usize].is_punct(".") {
            return false;
        }
        let name = previous_token.upper();
        name == "ARRAY" || name == "STRUCT" || name == "RANGE"
    }

    pub(crate) fn select_struct_items(&mut self, start: i32, end: i32) -> Vec<Vec<i32>> {
        let mut items = vec![];
        let mut item_start = start;
        let mut parens = 0;
        let mut brackets = 0;
        let mut angles = 0;
        for i in start..end {
            let t = self.tokens[i as usize].clone();
            if t.is_punct("(") {
                parens += 1;
            } else if t.is_punct(")") {
                parens -= 1;
            } else if t.is_punct("[") {
                brackets += 1;
            } else if t.is_punct("]") {
                brackets -= 1;
            } else if t.is_punct("<") && self.opens_type_arguments(i, angles) {
                angles += 1;
            } else if angles > 0 && t.is_punct(">") {
                angles -= 1;
            } else if angles > 0 && t.is_punct(">>") {
                angles = 0.max(angles - 2);
            } else if t.is_punct(",") && parens == 0 && brackets == 0 && angles == 0 {
                items.push(vec![item_start, i]);
                item_start = i + 1;
            }
        }
        if self.next_significant(item_start, end) >= 0 {
            items.push(vec![item_start, end]);
        }
        items
    }

    pub(crate) fn top_level_as(&mut self, start: i32, end: i32) -> i32 {
        let mut parens = 0;
        let mut brackets = 0;
        for i in start..end {
            let t = &self.tokens[i as usize];
            if t.is_punct("(") {
                parens += 1;
            } else if t.is_punct(")") {
                parens -= 1;
            } else if t.is_punct("[") {
                brackets += 1;
            } else if t.is_punct("]") {
                brackets -= 1;
            } else if parens == 0 && brackets == 0 && t.is_keyword("AS") {
                return i;
            }
        }
        -1
    }
}

impl<'a> Translator<'a> {
    pub(crate) fn expand_having_struct_alias_fields(&mut self) -> Res<()> {
        let mut having = self.tokens.len() as i32 - 1;
        while having >= 0 {
            let h = having;
            having -= 1;
            if !self.tokens[h as usize].is_keyword("HAVING") {
                continue;
            }

            let depth = self.parenthesis_depth(h)?;
            let select = self.preceding_select(h, depth)?;
            if select < 0 {
                continue;
            }
            let aliases = self.struct_select_aliases(select, h, depth)?;
            if aliases.is_empty() {
                continue;
            }
            let end = self.clause_end(h + 1, depth)?;
            self.replace_struct_alias_fields(h + 1, end, &aliases, false)?;
        }
        Ok(())
    }

    pub(crate) fn expand_qualify_struct_alias_fields(&mut self) -> Res<()> {
        let mut qualify = self.tokens.len() as i32 - 1;
        while qualify >= 0 {
            let q = qualify;
            qualify -= 1;
            if !self.tokens[q as usize].is_keyword("QUALIFY") {
                continue;
            }
            let depth = self.parenthesis_depth(q)?;
            let select = self.preceding_select(q, depth)?;
            if select < 0 {
                continue;
            }
            let quantifier = self.next_significant(select + 1, q);
            let list_start = if quantifier >= 0
                && (self.tokens[quantifier as usize].is_keyword("DISTINCT")
                    || self.tokens[quantifier as usize].is_keyword("ALL"))
            {
                quantifier
            } else {
                select
            };
            let aliases = self.struct_select_aliases(list_start, q, depth)?;
            if !aliases.is_empty() {
                let end = self.clause_end(q + 1, depth)?;
                self.replace_struct_alias_fields(q + 1, end, &aliases, true)?;
            }
        }
        Ok(())
    }

    pub(crate) fn wrap_set_operations_ordered_by_field(&mut self) -> Res<()> {
        let mut order = self.tokens.len() as i32 - 1;
        while order >= 0 {
            let o = order;
            order -= 1;
            let by = self.next_significant(o + 1, self.tokens.len() as i32);
            if !self.tokens[o as usize].is_keyword("ORDER")
                || by < 0
                || !self.tokens[by as usize].is_keyword("BY")
                || o > 0
                    && self.tokens[(o - 1) as usize]
                        .text
                        .contains("_floci_set_operation")
            {
                continue;
            }
            let depth = self.parenthesis_depth(o)?;
            let mut start = o;
            let mut set_operation = false;
            let mut i = o - 1;
            while i >= 0 && self.parenthesis_depth(i)? >= depth {
                if self.parenthesis_depth(i)? != depth {
                    i -= 1;
                    continue;
                }
                let token = self.tokens[i as usize].clone();
                let quantifier = self.next_significant(i + 1, o);
                set_operation |= (token.is_keyword("UNION")
                    || token.is_keyword("INTERSECT")
                    || token.is_keyword("EXCEPT"))
                    && quantifier >= 0
                    && (self.tokens[quantifier as usize].is_keyword("ALL")
                        || self.tokens[quantifier as usize].is_keyword("DISTINCT"));
                start = i;
                i -= 1;
            }
            if !set_operation {
                continue;
            }
            let end = self.clause_end(by + 1, depth)?;
            if !self.reads_field(by + 1, end)? {
                continue;
            }
            let body = self.query_body_start(start, o, depth)?;
            if body < 0 || self.set_operation_branch(start)? {
                continue;
            }
            self.tokens.insert(
                o as usize,
                Token::raw(format!(
                    ") AS {} ",
                    crate::bq::meta::quote_ident("_floci_set_operation")
                )),
            );
            self.tokens
                .insert(body as usize, Token::raw("SELECT * FROM ("));
        }
        Ok(())
    }

    pub(crate) fn set_operation_branch(&mut self, start: i32) -> Res<bool> {
        let open = self.significant_before(start);
        if open < 0 || !self.tokens[open as usize].is_punct("(") {
            return Ok(false);
        }
        let before = self.significant_before(open);
        let close = self.matching_paren(open)?;
        let after = self.next_significant(close + 1, self.tokens.len() as i32);
        Ok(before >= 0
            && (self.tokens[before as usize].is_keyword("ALL")
                || self.tokens[before as usize].is_keyword("DISTINCT"))
            || after >= 0
                && (self.tokens[after as usize].is_keyword("UNION")
                    || self.tokens[after as usize].is_keyword("INTERSECT")
                    || self.tokens[after as usize].is_keyword("EXCEPT")))
    }

    pub(crate) fn reads_field(&mut self, start: i32, end: i32) -> Res<bool> {
        let mut i = start;
        while i < end {
            if self.tokens[i as usize].is_punct("(") {
                let close = self.matching_paren(i)?;
                if self.is_query(i + 1, close)? {
                    i = self.matching_paren(i)? + 1;
                    continue;
                }
            }
            let dot = self.next_significant(i + 1, end);
            let field = if dot < 0 {
                -1
            } else {
                self.next_significant(dot + 1, end)
            };
            if is_name(&self.tokens[i as usize])
                && dot >= 0
                && self.tokens[dot as usize].is_punct(".")
                && field >= 0
                && (self.tokens[field as usize].kind == Kind::Ident
                    || self.tokens[field as usize].kind == Kind::Qident)
            {
                return Ok(true);
            }
            i += 1;
        }
        Ok(false)
    }

    pub(crate) fn query_body_start(&mut self, start: i32, end: i32, depth: i32) -> Res<i32> {
        if !self.tokens[start as usize].is_keyword("WITH") {
            return Ok(start);
        }
        let mut i = start + 1;
        while i < end {
            if self.parenthesis_depth(i)? != depth {
                i += 1;
                continue;
            }
            let token = self.tokens[i as usize].clone();
            if token.is_keyword("SELECT") {
                return Ok(i);
            }
            if token.is_punct("(") {
                let before = self.significant_before(i);
                if before >= 0 && self.tokens[before as usize].is_keyword("AS") {
                    i = self.matching_paren(i)? + 1;
                    continue;
                }
                return Ok(i);
            }
            i += 1;
        }
        Ok(-1)
    }

    pub(crate) fn expand_order_by_struct_alias_fields(&mut self) -> Res<()> {
        let mut order = self.tokens.len() as i32 - 1;
        while order >= 0 {
            let o = order;
            order -= 1;
            let by = self.next_significant(o + 1, self.tokens.len() as i32);
            if !self.tokens[o as usize].is_keyword("ORDER")
                || by < 0
                || !self.tokens[by as usize].is_keyword("BY")
            {
                continue;
            }
            let depth = self.parenthesis_depth(o)?;
            let select = self.preceding_select(o, depth)?;
            if select < 0
                || self.follows_set_operator(select)
                || self.leaves_depth(select, o, depth)?
            {
                continue;
            }
            let quantifier = self.next_significant(select + 1, o);
            let list_start = if quantifier >= 0
                && (self.tokens[quantifier as usize].is_keyword("DISTINCT")
                    || self.tokens[quantifier as usize].is_keyword("ALL"))
            {
                quantifier
            } else {
                select
            };
            let aliases = self.struct_select_aliases(list_start, o, depth)?;
            let mut paths = self.column_path_select_aliases(list_start, o, depth)?;
            paths.retain(|k, _| !aliases.contains_key(k));
            if !aliases.is_empty() {
                let end = self.clause_end(by + 1, depth)?;
                self.replace_struct_alias_fields(by + 1, end, &aliases, true)?;
            }
            if !paths.is_empty() {
                let end = self.clause_end(by + 1, depth)?;
                self.replace_column_path_alias_fields(by + 1, end, &paths)?;
            }
        }
        Ok(())
    }

    pub(crate) fn column_path_select_aliases(
        &mut self,
        select: i32,
        before: i32,
        depth: i32,
    ) -> Res<IndexMap<String, Vec<Tok>>> {
        let mut paths: IndexMap<String, Vec<Tok>> = IndexMap::new();
        let mut select_end = before;
        for i in select + 1..before {
            if self.parenthesis_depth(i)? == depth && self.is_from_clause(i) {
                select_end = i;
                break;
            }
        }
        let mut start = select + 1;
        for end in select + 1..=select_end {
            if end < select_end
                && !(self.parenthesis_depth(end)? == depth
                    && self.tokens[end as usize].is_punct(","))
            {
                continue;
            }
            let item = self.significant_2(start, end);
            start = end + 1;
            let n = item.len();
            if n < 3 || !item[n - 2].is_keyword("AS") || !is_name(&item[n - 1]) {
                continue;
            }
            let path = &item[..n - 2];
            let mut plain = path.len() % 2 == 1;
            let mut k = 0;
            while k < path.len() && plain {
                plain = if k % 2 == 0 {
                    is_name(&path[k])
                } else {
                    path[k].is_punct(".")
                };
                k += 1;
            }
            let alias = item[n - 1].identifier_text().to_lowercase();
            if plain && path.last().expect("path").identifier_text().to_lowercase() != alias {
                paths.insert(alias, path.to_vec());
            }
        }
        Ok(paths)
    }

    pub(crate) fn replace_column_path_alias_fields(
        &mut self,
        start: i32,
        end: i32,
        paths: &IndexMap<String, Vec<Tok>>,
    ) -> Res<()> {
        let nested_query = self.nested_query_positions(start, end)?;
        let inlined = self.inlined_field_positions(start, end);
        let mut i = end - 1;
        while i >= start {
            let t = self.tokens[i as usize].clone();
            if nested_query[i as usize]
                || inlined[i as usize]
                || !is_name(&t)
                || self.renamed_paths.contains_key(&t)
            {
                i -= 1;
                continue;
            }
            let before = self.previous_significant_before(i);
            let dot = self.next_significant(i + 1, end);
            if before >= start && self.tokens[before as usize].is_punct(".")
                || dot < 0
                || !self.tokens[dot as usize].is_punct(".")
            {
                i -= 1;
                continue;
            }
            if let Some(path) = paths.get(&t.identifier_text().to_lowercase()) {
                self.renamed_paths.insert(
                    &path[0],
                    RenamedPath {
                        alias: t.identifier_text().to_string(),
                        names: path.len() as i32 / 2 + 1,
                    },
                );
                self.tokens.remove(i as usize);
                self.tokens
                    .splice(i as usize..i as usize, path.iter().cloned());
            }
            i -= 1;
        }
        Ok(())
    }
}

pub(crate) static ORDER_BY_END_KEYWORDS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    [
        "LIMIT",
        "OFFSET",
        "FETCH",
        "ROWS",
        "RANGE",
        "GROUPS",
        "UNION",
        "INTERSECT",
        "EXCEPT",
    ]
    .into_iter()
    .collect()
});

pub(crate) static NAN_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:[+-]?nan)$").expect("valid regex"));

pub(crate) static VOLATILE_FUNCTIONS: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| ["RAND", "GENERATE_UUID"].into_iter().collect());

pub(crate) fn has_float_field(fields: &[TableFieldSchema]) -> bool {
    for field in fields {
        if field.type_.as_deref() == Some("FLOAT")
            || field.type_.as_deref() == Some("FLOAT64")
            || field.fields.as_deref().is_some_and(has_float_field)
        {
            return true;
        }
    }
    false
}

impl<'a> Translator<'a> {
    pub(crate) fn order_nan_like_big_query(&mut self) -> Res<()> {
        if !self.may_hold_nan()? {
            return Ok(());
        }
        let mut order = self.tokens.len() as i32 - 1;
        while order >= 0 {
            let o = order;
            order -= 1;
            let by = self.next_significant(o + 1, self.tokens.len() as i32);
            if !self.tokens[o as usize].is_keyword("ORDER")
                || by < 0
                || !self.tokens[by as usize].is_keyword("BY")
            {
                continue;
            }
            let depth = self.parenthesis_depth(o)?;
            if self.has_set_operator_before(o, depth)? || self.in_distinct_aggregate(o, depth)? {
                continue;
            }
            let mut end = by + 1;
            while end < self.tokens.len() as i32 {
                let t = self.tokens[end as usize].clone();
                let at_depth = self.parenthesis_depth(end)? == depth;
                if at_depth && t.is_punct(")") {
                    break;
                }
                if at_depth
                    && t.kind == Kind::Ident
                    && ORDER_BY_END_KEYWORDS.contains(t.upper().as_str())
                    && !self.is_preceded_by_dot(end)
                {
                    break;
                }
                end += 1;
            }
            if end < self.tokens.len() as i32 && self.tokens[end as usize].is_keyword("RANGE")
                || self.named_window_extended_by_range(o, depth)?
                || self.groups_by_all(o, depth)?
            {
                continue;
            }
            let aliases = self.select_alias_expressions(o, depth)?;
            let mut keys: Vec<[i32; 2]> = vec![];
            let mut start = by + 1;
            let mut nesting = 0;
            for i in by + 1..=end {
                let token = if i == end {
                    None
                } else {
                    Some(self.tokens[i as usize].clone())
                };
                if let Some(t) = &token {
                    if t.is_punct("[") || t.is_punct("{") {
                        nesting += 1;
                    } else if t.is_punct("]") || t.is_punct("}") {
                        nesting -= 1;
                    }
                }
                if i == end
                    || nesting == 0
                        && self.parenthesis_depth(i)? == depth
                        && token.as_ref().is_some_and(|t| t.is_punct(","))
                {
                    keys.push([start, i]);
                    start = i + 1;
                }
            }
            for key in keys.iter().rev() {
                self.add_nan_sort_key(key[0], key[1], &aliases);
            }
        }
        Ok(())
    }

    pub(crate) fn may_hold_nan(&mut self) -> Res<bool> {
        for i in 0..self.tokens.len() as i32 {
            let token = self.tokens[i as usize].clone();
            let next = self.next_significant(i + 1, self.tokens.len() as i32);
            if token.kind == Kind::String
                && token.value.as_deref().is_some_and(|v| NAN_TEXT.is_match(v))
            {
                return Ok(true);
            }
            if token.is_keyword("IEEE_DIVIDE")
                && next >= 0
                && self.tokens[next as usize].is_punct("(")
            {
                return Ok(true);
            }
            if (token.is_keyword("FROM") || token.is_keyword("JOIN"))
                && next >= 0
                && self.reads_float_column(next)?
            {
                return Ok(true);
            }
        }
        Ok(self.parameters.has_float())
    }

    pub(crate) fn reads_float_column(&mut self, start: i32) -> Res<bool> {
        let first = self.tokens[start as usize].clone();
        if first.kind != Kind::Ident && first.kind != Kind::Qident {
            return Ok(false);
        }
        let mut segments = path_segments(&first);
        let mut dot = self.next_significant(start + 1, self.tokens.len() as i32);
        while dot >= 0 && self.tokens[dot as usize].is_punct(".") {
            let part = self.next_significant(dot + 1, self.tokens.len() as i32);
            if part < 0 {
                break;
            }
            segments.extend(path_segments(&self.tokens[part as usize].clone()));
            dot = self.next_significant(part + 1, self.tokens.len() as i32);
        }
        let reference = self.table_ref_or_null(&segments)?;
        let fields = reference.and_then(|r| (self.fields_of)(&r));
        Ok(fields.is_some_and(|f| has_float_field(&f)))
    }

    pub(crate) fn has_set_operator_before(&mut self, order: i32, depth: i32) -> Res<bool> {
        let mut i = order - 1;
        while i >= 0 && self.parenthesis_depth(i)? >= depth {
            let token = self.tokens[i as usize].clone();
            if self.parenthesis_depth(i)? == depth
                && (token.is_keyword("UNION")
                    || token.is_keyword("INTERSECT")
                    || token.is_keyword("EXCEPT"))
            {
                return Ok(true);
            }
            i -= 1;
        }
        Ok(false)
    }

    pub(crate) fn in_distinct_aggregate(&mut self, order: i32, depth: i32) -> Res<bool> {
        let mut i = order - 1;
        while i >= 0 {
            if self.tokens[i as usize].is_punct("(") && self.parenthesis_depth(i)? == depth - 1 {
                let name = self.previous_significant_before(i);
                let first = self.next_significant(i + 1, order);
                return Ok(name >= 0
                    && self.tokens[name as usize].kind == Kind::Ident
                    && !self.tokens[name as usize].is_keyword("OVER")
                    && first >= 0
                    && self.tokens[first as usize].is_keyword("DISTINCT"));
            }
            i -= 1;
        }
        Ok(false)
    }

    pub(crate) fn groups_by_all(&mut self, order: i32, depth: i32) -> Res<bool> {
        let window = self.window_specification_open(order, depth)?;
        let select = if window >= 0 {
            self.preceding_select(window, depth - 1)?
        } else {
            self.preceding_select(order, depth)?
        };
        if select < 0 {
            return Ok(false);
        }
        let query_depth = self.parenthesis_depth(select)?;
        for i in select..order {
            let by = if self.tokens[i as usize].is_keyword("GROUP")
                && self.parenthesis_depth(i)? == query_depth
            {
                self.next_significant(i + 1, order)
            } else {
                -1
            };
            let all = if by < 0 {
                -1
            } else {
                self.next_significant(by + 1, order)
            };
            if all >= 0
                && self.tokens[by as usize].is_keyword("BY")
                && self.tokens[all as usize].is_keyword("ALL")
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn window_specification_open(&mut self, order: i32, depth: i32) -> Res<i32> {
        if depth == 0 {
            return Ok(-1);
        }
        let mut i = order - 1;
        while i >= 0 {
            if self.tokens[i as usize].is_punct("(") && self.parenthesis_depth(i)? == depth - 1 {
                let before = self.previous_significant_before(i);
                let first = self.next_significant(i + 1, order + 1);
                let query = first >= 0
                    && (self.tokens[first as usize].is_keyword("SELECT")
                        || self.tokens[first as usize].is_keyword("WITH")
                        || self.tokens[first as usize].is_punct("("));
                let window = before >= 0
                    && (self.tokens[before as usize].is_keyword("OVER")
                        || self.tokens[before as usize].is_keyword("AS") && !query);
                return Ok(if window { i } else { -1 });
            }
            i -= 1;
        }
        Ok(-1)
    }

    pub(crate) fn named_window_extended_by_range(&mut self, order: i32, depth: i32) -> Res<bool> {
        let open = self.window_specification_open(order, depth)?;
        let as_ = if open < 0 {
            -1
        } else {
            self.previous_significant_before(open)
        };
        let name = if as_ < 0 {
            -1
        } else {
            self.previous_significant_before(as_)
        };
        if name < 0
            || !self.tokens[as_ as usize].is_keyword("AS")
            || self.tokens[name as usize].kind != Kind::Ident
                && self.tokens[name as usize].kind != Kind::Qident
        {
            return Ok(false);
        }
        let window = self.tokens[name as usize].identifier_text().to_string();
        for i in 0..self.tokens.len() as i32 {
            let paren = if self.tokens[i as usize].is_keyword("OVER") {
                self.next_significant(i + 1, self.tokens.len() as i32)
            } else {
                -1
            };
            let reference = if paren < 0 {
                -1
            } else {
                self.next_significant(paren + 1, self.tokens.len() as i32)
            };
            let frame = if reference < 0 {
                -1
            } else {
                self.next_significant(reference + 1, self.tokens.len() as i32)
            };
            if frame >= 0
                && self.tokens[paren as usize].is_punct("(")
                && (self.tokens[reference as usize].kind == Kind::Ident
                    || self.tokens[reference as usize].kind == Kind::Qident)
                && equals_ignore_case(self.tokens[reference as usize].identifier_text(), &window)
                && self.tokens[frame as usize].is_keyword("RANGE")
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn select_alias_expressions(
        &mut self,
        order: i32,
        depth: i32,
    ) -> Res<IndexMap<String, Vec<Tok>>> {
        let select = if self.window_specification_open(order, depth)? >= 0 {
            -1
        } else {
            self.preceding_select(order, depth)?
        };
        let items = if select < 0 || self.leaves_depth(select, order, depth)? {
            None
        } else {
            self.select_items(select)
        };
        let Some(items) = items else {
            return Ok(IndexMap::new());
        };
        let mut aliases: IndexMap<String, Vec<Tok>> = IndexMap::new();
        for item in &items {
            let Some(name) = self.output_name(item[0], item[1]) else {
                continue;
            };
            let item_depth = self.parenthesis_depth(item[0])?;
            let mut as_ = -1;
            for i in item[0]..item[1] {
                if self.parenthesis_depth(i)? == item_depth
                    && self.tokens[i as usize].is_keyword("AS")
                {
                    as_ = i;
                }
            }
            let first = self.next_significant(item[0], item[1]);
            let mut last = self.previous_significant_before(if as_ < 0 { item[1] } else { as_ });
            let before_last = if as_ < 0 && last > first {
                self.previous_significant_before(last)
            } else {
                -1
            };
            if before_last >= first
                && !self.tokens[before_last as usize].is_punct(".")
                && (self.tokens[last as usize].kind == Kind::Ident
                    || self.tokens[last as usize].kind == Kind::Qident)
                && equals_ignore_case(self.tokens[last as usize].identifier_text(), &name)
            {
                last = before_last;
            }
            if first >= 0 && last >= first {
                aliases
                    .entry(name.to_lowercase())
                    .or_insert_with(|| self.tokens[first as usize..=last as usize].to_vec());
            }
        }
        Ok(aliases)
    }

    pub(crate) fn add_nan_sort_key(
        &mut self,
        start: i32,
        end: i32,
        aliases: &IndexMap<String, Vec<Tok>>,
    ) {
        let mut last = self.previous_significant_before(end);
        let mut nulls = String::new();
        if last > start
            && (self.tokens[last as usize].is_keyword("FIRST")
                || self.tokens[last as usize].is_keyword("LAST"))
        {
            let before = self.previous_significant_before(last);
            if before > start && self.tokens[before as usize].is_keyword("NULLS") {
                nulls = format!(" NULLS {}", self.tokens[last as usize].upper());
                last = self.previous_significant_before(before);
            }
        }
        let mut direction = "";
        if last > start
            && (self.tokens[last as usize].is_keyword("ASC")
                || self.tokens[last as usize].is_keyword("DESC"))
        {
            direction = if self.tokens[last as usize].is_keyword("DESC") {
                " DESC"
            } else {
                ""
            };
            last = self.previous_significant_before(last);
        }
        let first = self.next_significant(start, end);
        if first < 0
            || last < first
            || first == last && self.tokens[first as usize].kind == Kind::Number
        {
            return;
        }
        let mut key: Vec<Tok> = self.tokens[first as usize..=last as usize].to_vec();
        let first_token = self.tokens[first as usize].clone();
        if first == last && (first_token.kind == Kind::Ident || first_token.kind == Kind::Qident) {
            let aliased = aliases.get(&first_token.identifier_text().to_lowercase());
            if aliased.is_some_and(|a| {
                a.iter().any(|t| {
                    t.is_keyword("OVER")
                        || t.kind == Kind::Ident && VOLATILE_FUNCTIONS.contains(t.upper().as_str())
                })
            }) {
                return;
            }
            if let Some(a) = aliased {
                key = a.clone();
            }
        }
        if key.iter().any(|t| t.kind == Kind::PositionalParam) {
            return;
        }
        let mut flag: Vec<Tok> = vec![Token::raw("(CASE WHEN (")];
        flag.extend(key.iter().cloned());
        flag.push(Token::raw(") IS NULL THEN NULL WHEN typeof("));
        flag.extend(key.iter().cloned());
        flag.push(Token::raw(
            ") IN ('DOUBLE', 'FLOAT') AND isnan(TRY_CAST(CAST((",
        ));
        flag.extend(key.iter().cloned());
        flag.push(Token::raw(format!(
            ") AS VARCHAR) AS DOUBLE)) THEN 0 ELSE 1 END){direction}{nulls}, "
        )));
        self.tokens.splice(first as usize..first as usize, flag);
    }

    pub(crate) fn follows_set_operator(&mut self, select: i32) -> bool {
        let before = self.significant_before(select);
        before >= 0 && {
            let t = &self.tokens[before as usize];
            t.is_keyword("UNION")
                || t.is_keyword("INTERSECT")
                || t.is_keyword("EXCEPT")
                || t.is_keyword("ALL")
                || t.is_keyword("DISTINCT")
        }
    }

    pub(crate) fn leaves_depth(&mut self, from: i32, to: i32, depth: i32) -> Res<bool> {
        for i in from..to {
            if self.parenthesis_depth(i)? < depth {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl<'a> Translator<'a> {
    pub(crate) fn replace_struct_alias_fields(
        &mut self,
        start: i32,
        end: i32,
        aliases: &IndexMap<String, StructFields>,
        order_by: bool,
    ) -> Res<()> {
        let mut end = end;
        let nested_query = self.nested_query_positions(start, end)?;
        let inlined = self.inlined_field_positions(start, end);
        let mut i = end - 1;
        while i >= start {
            let alias = self.tokens[i as usize].clone();
            if nested_query[i as usize]
                || inlined[i as usize]
                || self.renamed_paths.contains_key(&alias)
            {
                i -= 1;
                continue;
            }
            let before = self.previous_significant_before(i);
            if before >= start && self.tokens[before as usize].is_punct(".") {
                i -= 1;
                continue;
            }
            let dot = self.next_significant(i + 1, end);
            let mut field = if dot < 0 {
                -1
            } else {
                self.next_significant(dot + 1, end)
            };
            if (alias.kind != Kind::Ident && alias.kind != Kind::Qident)
                || dot < 0
                || field < 0
                || !self.tokens[dot as usize].is_punct(".")
                || (self.tokens[field as usize].kind != Kind::Ident
                    && self.tokens[field as usize].kind != Kind::Qident)
            {
                i -= 1;
                continue;
            }
            let fields = aliases.get(&alias.identifier_text().to_lowercase());
            let field_key = self.tokens[field as usize].identifier_text().to_lowercase();
            let anonymous_fields: IndexSet<Vec<String>> = match fields {
                None => IndexSet::new(),
                Some(f) => self
                    .anonymous_struct_fields
                    .get(f)
                    .cloned()
                    .unwrap_or_default(),
            };
            let mut expression: Option<Vec<Tok>> = match fields {
                Some(f) if !anonymous_fields.contains(&vec![field_key.clone()]) => {
                    f.borrow().get(&field_key).cloned()
                }
                _ => None,
            };
            if fields.is_some() && expression.is_none() && order_by {
                let outermost = self.parenthesis_depth(start)? == 0;
                let field_text = self.tokens[field as usize].identifier_text().to_string();
                self.missing_struct_fields.push(MissingStructField {
                    alias: alias.identifier_text().to_string(),
                    field: field_text.clone(),
                    outermost,
                    anonymous_fields: anonymous_fields.clone(),
                    parents: vec![],
                });
                let message = format!("Field name {field_text} does not exist in STRUCT");
                expression = Some(vec![Token::raw(format!(
                    "error('{}')",
                    message.replace('\'', "''")
                ))]);
            }
            if expression.is_some() && order_by && !anonymous_fields.is_empty() {
                let mut path = vec![field_key.clone()];
                let mut last = field;
                let mut next_dot = self.next_significant(last + 1, end);
                let mut next = if next_dot < 0 {
                    -1
                } else {
                    self.next_significant(next_dot + 1, end)
                };
                while next >= 0
                    && self.tokens[next_dot as usize].is_punct(".")
                    && (self.tokens[next as usize].kind == Kind::Ident
                        || self.tokens[next as usize].kind == Kind::Qident)
                {
                    let parents = path.clone();
                    path.push(self.tokens[next as usize].identifier_text().to_lowercase());
                    if anonymous_fields.contains(&path) {
                        let name = self.tokens[next as usize].identifier_text().to_string();
                        let outermost = self.parenthesis_depth(start)? == 0;
                        self.missing_struct_fields.push(MissingStructField {
                            alias: alias.identifier_text().to_string(),
                            field: name.clone(),
                            outermost,
                            anonymous_fields: anonymous_fields.clone(),
                            parents,
                        });
                        let message = format!("Field name {name} does not exist in STRUCT");
                        expression = Some(vec![Token::raw(format!(
                            "error('{}')",
                            message.replace('\'', "''")
                        ))]);
                        field = next;
                        break;
                    }
                    last = next;
                    next_dot = self.next_significant(last + 1, end);
                    next = if next_dot < 0 {
                        -1
                    } else {
                        self.next_significant(next_dot + 1, end)
                    };
                }
            }
            let Some(expression) = expression else {
                i -= 1;
                continue;
            };
            let mut replacement: Vec<Tok> =
                vec![Token::raw(if order_by { "list_extract([" } else { "(" })];
            replacement.extend(expression);
            replacement.push(Token::raw(if order_by { "], 1)" } else { ")" }));
            let replacement_len = replacement.len() as i32;
            self.tokens
                .splice(i as usize..(field + 1) as usize, replacement);
            end += replacement_len - (field + 1 - i);
            i -= 1;
        }
        Ok(())
    }

    pub(crate) fn inlined_field_positions(&mut self, start: i32, end: i32) -> Vec<bool> {
        let mut inlined = vec![false; end.max(0) as usize];
        let mut depth = 0;
        for i in start..end {
            let token = &self.tokens[i as usize];
            if token.kind == Kind::Raw && (token.text == "(" || token.text == "list_extract([") {
                depth += 1;
            } else if token.kind == Kind::Raw && (token.text == ")" || token.text == "], 1)") {
                depth -= 1;
            }
            inlined[i as usize] = depth > 0;
        }
        inlined
    }

    pub(crate) fn nested_query_positions(&mut self, start: i32, end: i32) -> Res<Vec<bool>> {
        let mut nested = vec![false; end.max(0) as usize];
        let mut query_parentheses: Vec<bool> = vec![];
        let mut query_depth = 0;
        for i in start..end {
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(") {
                let close = self.matching_paren(i)?;
                let query = close < end && self.is_query(i + 1, close)?;
                query_parentheses.push(query);
                if query {
                    query_depth += 1;
                }
            }
            nested[i as usize] = query_depth > 0;
            if token.is_punct(")")
                && let Some(query) = query_parentheses.pop()
                    && query {
                        query_depth -= 1;
                    }
        }
        Ok(nested)
    }

    pub(crate) fn parenthesis_depth(&mut self, end: i32) -> Res<i32> {
        Ok(depth_before(&self.tokens, end))
    }
}

pub(crate) fn depth_before(tokens: &[Tok], end: i32) -> i32 {
    let size = tokens.len() as i32;
    if end < 0 || end > size {
        panic!("Index: {end}, Size: {size}");
    }
    let mut depth = 0;
    for token in &tokens[..end as usize] {
        if token.is_punct("(") {
            depth += 1;
        } else if token.is_punct(")") {
            depth -= 1;
        }
    }
    depth
}

impl<'a> Translator<'a> {
    pub(crate) fn enclosing_select(&mut self, before: i32) -> Res<i32> {
        let mut level = self.parenthesis_depth(before)?;
        let mut i = before - 1;
        while i >= 0 {
            let depth = self.parenthesis_depth(i)?;
            if depth < level {
                level = depth;
            }
            if depth == level && self.tokens[i as usize].is_keyword("SELECT") {
                return Ok(i);
            }
            i -= 1;
        }
        Ok(-1)
    }

    pub(crate) fn preceding_select(&mut self, before: i32, depth: i32) -> Res<i32> {
        let mut i = before - 1;
        while i >= 0 {
            if self.parenthesis_depth(i)? == depth && self.tokens[i as usize].is_keyword("SELECT") {
                return Ok(i);
            }
            i -= 1;
        }
        Ok(-1)
    }

    pub(crate) fn clause_end(&mut self, start: i32, depth: i32) -> Res<i32> {
        for i in start..self.tokens.len() as i32 {
            let token = self.tokens[i as usize].clone();
            let d = self.parenthesis_depth(i)?;
            if d < depth
                || d == depth
                    && token.kind == Kind::Ident
                    && CLAUSE_END_KEYWORDS.contains(token.upper().as_str())
            {
                return Ok(i);
            }
        }
        Ok(self.tokens.len() as i32)
    }

    pub(crate) fn struct_select_aliases(
        &mut self,
        select: i32,
        before: i32,
        depth: i32,
    ) -> Res<IndexMap<String, StructFields>> {
        let mut aliases: IndexMap<String, StructFields> = IndexMap::new();
        let mut start = select + 1;
        let mut select_end = before;
        for i in start..before {
            if self.parenthesis_depth(i)? == depth && self.is_from_clause(i) {
                select_end = i;
                break;
            }
        }
        let mut brace_depth = 0;
        for end in select + 1..=select_end {
            let token = if end == select_end {
                None
            } else {
                Some(self.tokens[end as usize].clone())
            };
            let at_end = end == select_end
                || brace_depth == 0
                    && self.parenthesis_depth(end)? == depth
                    && token.as_ref().is_some_and(|t| t.is_punct(","));
            if at_end {
                self.add_struct_select_alias(start, end, &mut aliases)?;
                start = end + 1;
            }
            if token.as_ref().is_some_and(|t| t.is_punct("{")) {
                brace_depth += 1;
            } else if token.as_ref().is_some_and(|t| t.is_punct("}")) {
                brace_depth -= 1;
            }
        }
        Ok(aliases)
    }

    pub(crate) fn add_struct_select_alias(
        &mut self,
        start: i32,
        end: i32,
        aliases: &mut IndexMap<String, StructFields>,
    ) -> Res<()> {
        let mut as_ = -1;
        let mut i = end - 1;
        while i >= start {
            if self.tokens[i as usize].is_keyword("AS") {
                as_ = i;
                break;
            }
            i -= 1;
        }
        let alias = if as_ < 0 {
            -1
        } else {
            self.next_significant(as_ + 1, end)
        };
        let open = self.next_significant(start, if as_ < 0 { end } else { as_ });
        if alias < 0 || open < 0 {
            return Ok(());
        }
        let close;
        
        let fields = if self.tokens[open as usize].is_punct("{") {
            close = self.matching_brace(open);
            self.struct_fields(open, close)
        } else if self.tokens[open as usize].is_keyword("STRUCT") {
            let parenthesis = self.next_significant(open + 1, as_);
            if parenthesis < 0 || !self.tokens[parenthesis as usize].is_punct("(") {
                return Ok(());
            }
            close = self.matching_paren(parenthesis)?;
            self.google_sql_struct_fields_shared(parenthesis, close)?
        } else if self.tokens[open as usize].is_punct("(")
            && self.plain_select_as_struct(open)? >= 0
        {
            close = self.matching_paren(open)?;
            let struct_open = self.plain_select_as_struct(open)?;
            self.google_sql_struct_fields_shared(struct_open, close)?
        } else {
            return Ok(());
        };
        if close >= as_ {
            return Ok(());
        }
        if !fields.borrow().is_empty() {
            aliases.insert(
                self.tokens[alias as usize].identifier_text().to_lowercase(),
                fields,
            );
        }
        Ok(())
    }

    pub(crate) fn plain_select_as_struct(&mut self, open: i32) -> Res<i32> {
        let close = self.matching_paren(open)?;
        let select = self.next_significant(open + 1, close);
        let as_ = if select < 0 {
            -1
        } else {
            self.next_significant(select + 1, close)
        };
        let struct_ = if as_ < 0 {
            -1
        } else {
            self.next_significant(as_ + 1, close)
        };
        if struct_ < 0
            || !self.tokens[select as usize].is_keyword("SELECT")
            || !self.tokens[as_ as usize].is_keyword("AS")
            || !self.tokens[struct_ as usize].is_keyword("STRUCT")
        {
            return Ok(-1);
        }
        let depth = self.parenthesis_depth(struct_)?;
        let mut i = struct_ + 1;
        while i < close {
            let token = self.tokens[i as usize].clone();
            if token.is_punct("(") {
                let inner = self.matching_paren(i)?;
                if inner < close && self.is_query(i + 1, inner)? {
                    i = self.matching_paren(i)? + 1;
                    continue;
                }
            }
            if self.parenthesis_depth(i)? == depth
                && token.kind == Kind::Ident
                && (token.is_keyword("FROM")
                    || CLAUSE_END_KEYWORDS.contains(token.upper().as_str()))
            {
                return Ok(-1);
            }
            let next = self.next_significant(i + 1, close);
            if token.is_keyword("OVER")
                || token.kind == Kind::Ident
                    && self.aggregate_call_open(i, close) >= 0
                    && next >= 0
                    && self.tokens[next as usize].is_punct("(")
            {
                return Ok(-1);
            }
            i += 1;
        }
        Ok(struct_)
    }

    pub(crate) fn matching_brace(&mut self, open: i32) -> i32 {
        let mut depth = 0;
        for i in open..self.tokens.len() as i32 {
            if self.tokens[i as usize].is_punct("{") {
                depth += 1;
            } else if self.tokens[i as usize].is_punct("}") {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
        }
        self.tokens.len() as i32
    }

    pub(crate) fn struct_fields(&mut self, open: i32, close: i32) -> StructFields {
        let mut fields: IndexMap<String, Vec<Tok>> = IndexMap::new();
        let mut start = self.next_significant(open + 1, close);
        while start >= 0 && start < close {
            let key = self.tokens[start as usize].clone();
            let colon = self.next_significant(start + 1, close);
            let value = if colon < 0 {
                -1
            } else {
                self.next_significant(colon + 1, close)
            };
            if key.kind != Kind::String
                || colon < 0
                || !self.tokens[colon as usize].is_punct(":")
                || value < 0
            {
                return Rc::new(std::cell::RefCell::new(IndexMap::new()));
            }
            let mut end = value;
            let mut nesting = 0;
            while end < close {
                let token = &self.tokens[end as usize];
                if token.is_punct("(") || token.is_punct("{") || token.is_punct("[") {
                    nesting += 1;
                } else if token.is_punct(")") || token.is_punct("}") || token.is_punct("]") {
                    nesting -= 1;
                } else if nesting == 0 && token.is_punct(",") {
                    break;
                }
                end += 1;
            }
            fields.insert(
                key.val().to_lowercase(),
                self.tokens[value as usize..end as usize].to_vec(),
            );
            start = self.next_significant(end + 1, close);
        }
        Rc::new(std::cell::RefCell::new(fields))
    }

    pub(crate) fn add_nested_anonymous_fields(
        &mut self,
        start: i32,
        end: i32,
        field: &str,
        anonymous: &mut IndexSet<Vec<String>>,
    ) -> Res<()> {
        let keyword = self.next_significant(start, end);
        if keyword >= 0 && self.tokens[keyword as usize].is_punct("[") {
            let bracket = self.matching_bracket(keyword);
            if bracket < 0 || bracket >= end || self.next_significant(bracket + 1, end) >= 0 {
                return Ok(());
            }
            let element = self.next_significant(keyword + 1, bracket);
            if element >= 0 {
                let element_end = self.struct_argument_end(element, bracket);
                self.add_nested_anonymous_fields(element, element_end, field, anonymous)?;
            }
            return Ok(());
        }
        let open = if keyword < 0 {
            -1
        } else {
            self.next_significant(keyword + 1, end)
        };
        if open < 0
            || !self.tokens[keyword as usize].is_keyword("STRUCT")
            || !self.tokens[open as usize].is_punct("(")
        {
            return Ok(());
        }
        let close = self.matching_paren(open)?;
        if close < 0 || close >= end || self.next_significant(close + 1, end) >= 0 {
            return Ok(());
        }
        let fields = self.google_sql_struct_fields_shared(open, close)?;
        let paths = self
            .anonymous_struct_fields
            .get(&fields)
            .cloned()
            .unwrap_or_default();
        for path in paths {
            let mut nested = vec![field.to_string()];
            nested.extend(path);
            anonymous.insert(nested);
        }
        Ok(())
    }

    pub(crate) fn google_sql_struct_fields(
        &mut self,
        open: i32,
        close: i32,
    ) -> Res<IndexMap<String, Vec<Tok>>> {
        Ok(self
            .google_sql_struct_fields_shared(open, close)?
            .borrow()
            .clone())
    }

    pub(crate) fn google_sql_struct_fields_shared(
        &mut self,
        open: i32,
        close: i32,
    ) -> Res<StructFields> {
        let mut fields: IndexMap<String, Vec<Tok>> = IndexMap::new();
        let mut position = 1;
        let mut anonymous: IndexSet<Vec<String>> = IndexSet::new();
        let mut start = self.next_significant(open + 1, close);
        while start >= 0 && start < close {
            let end = self.struct_argument_end(start, close);
            let mut as_ = -1;
            let mut nesting = 0;
            for i in start..end {
                let token = &self.tokens[i as usize];
                if token.is_punct("(") || token.is_punct("{") || token.is_punct("[") {
                    nesting += 1;
                } else if token.is_punct(")") || token.is_punct("}") || token.is_punct("]") {
                    nesting -= 1;
                } else if nesting == 0 && token.is_keyword("AS") {
                    as_ = i;
                }
            }
            let field = if as_ < 0 {
                self.implicit_struct_field_name(start, end)
            } else {
                self.next_significant(as_ + 1, end)
            };
            if as_ < 0 && field < 0 {
                let mut anonymous_expression: Vec<Tok> =
                    self.tokens[start as usize..end as usize].to_vec();
                while anonymous_expression
                    .last()
                    .is_some_and(|t| t.kind == Kind::Space)
                {
                    anonymous_expression.pop();
                }
                let key = format!("_field_{position}");
                fields.insert(key.clone(), anonymous_expression);
                anonymous.insert(vec![key.clone()]);
                self.add_nested_anonymous_fields(start, end, &key, &mut anonymous)?;
                position += 1;
                start = self.next_significant(end + 1, close);
                continue;
            }
            if field < 0
                || (self.tokens[field as usize].kind != Kind::Ident
                    && self.tokens[field as usize].kind != Kind::Qident)
            {
                return Ok(Rc::new(std::cell::RefCell::new(IndexMap::new())));
            }
            let expression_end = if as_ < 0 { end } else { as_ };
            let mut expression: Vec<Tok> =
                self.tokens[start as usize..expression_end as usize].to_vec();
            while expression.last().is_some_and(|t| t.kind == Kind::Space) {
                expression.pop();
            }
            let field_token = self.tokens[field as usize].clone();
            let name = if as_ < 0 {
                path_segments(&field_token)
                    .last()
                    .expect("path segment")
                    .clone()
            } else {
                field_token.identifier_text().to_string()
            };
            fields.insert(name.to_lowercase(), expression);
            self.add_nested_anonymous_fields(
                start,
                expression_end,
                &name.to_lowercase(),
                &mut anonymous,
            )?;
            position += 1;
            start = self.next_significant(end + 1, close);
        }
        let fields: StructFields = Rc::new(std::cell::RefCell::new(fields));
        if !anonymous.is_empty() {
            self.anonymous_struct_fields.insert(&fields, anonymous);
        }
        Ok(fields)
    }

    pub(crate) fn implicit_struct_field_name(&mut self, start: i32, end: i32) -> i32 {
        let mut last = -1;
        let mut expect_name = true;
        for i in start..end {
            let token = &self.tokens[i as usize];
            if token.kind == Kind::Space {
                continue;
            }
            if expect_name && (token.kind == Kind::Ident || token.kind == Kind::Qident) {
                last = i;
            } else if expect_name || !token.is_punct(".") {
                return -1;
            }
            expect_name = !expect_name;
        }
        if expect_name { -1 } else { last }
    }

    pub(crate) fn struct_argument_end(&mut self, start: i32, close: i32) -> i32 {
        let mut nesting = 0;
        for i in start..close {
            let token = &self.tokens[i as usize];
            if token.is_punct("(") || token.is_punct("{") || token.is_punct("[") {
                nesting += 1;
            } else if token.is_punct(")") || token.is_punct("}") || token.is_punct("]") {
                nesting -= 1;
            } else if nesting == 0 && token.is_punct(",") {
                return i;
            }
        }
        close
    }

    pub(crate) fn matching_type_angle(&mut self, open_angle: i32) -> i32 {
        let mut depth = 0;
        for i in open_angle..self.tokens.len() as i32 {
            let token = &self.tokens[i as usize];
            if token.is_punct("<") {
                depth += 1;
            } else if token.kind == Kind::Punct
                && !token.text.is_empty()
                && token.text.chars().all(|c| c == '>')
            {
                depth -= jlen(&token.text);
            }
            if depth == 0 {
                return i;
            }
        }
        -1
    }

    pub(crate) fn strip_trailing_semicolons(&mut self) {
        while self
            .tokens
            .last()
            .is_some_and(|t| t.is_punct(";") || t.kind == Kind::Space)
        {
            self.tokens.pop();
        }
    }

    pub(crate) fn reject_scripts(&mut self) -> Res<()> {
        for t in &self.tokens {
            if t.is_punct(";") {
                return Err(invalid_query(
                    "Multi-statement scripts are not supported by the floci BigQuery emulator.",
                ));
            }
        }
        Ok(())
    }
}
