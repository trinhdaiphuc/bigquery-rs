#![expect(dead_code, reason = "Java entry points and fields kept for parity; not all have a Rust caller yet")]
#![expect(
    clippy::needless_range_loop,
    clippy::explicit_counter_loop,
    clippy::wrong_self_convention,
    clippy::type_complexity,
    reason = "kept line for line with the Java original so the two can be diffed"
)]
#[cfg(test)]
mod golden;
mod java;
mod lexer;
mod s1;
mod s2;
mod s3;
mod s4;
mod s5;
mod s6;
mod s7;
mod s8;

pub(crate) use java::*;
pub use lexer::{Kind, Lexer, Tok, Token};
pub(crate) use s1::*;
pub(crate) use s2::*;
pub(crate) use s4::*;
pub(crate) use s5::*;
pub(crate) use s6::*;
pub(crate) use s7::*;
pub(crate) use s8::*;

use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use regex::Regex;
use std::cell::{Cell, RefCell};
use std::sync::LazyLock;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TErr {
    pub status: u16,
    pub reason: Option<&'static str>,
    pub message: String,
}

pub type Res<T> = Result<T, TErr>;

pub fn invalid_query(message: impl Into<String>) -> TErr {
    TErr {
        status: 400,
        reason: Some("invalidQuery"),
        message: message.into(),
    }
}

pub fn not_found(message: impl Into<String>) -> TErr {
    TErr {
        status: 404,
        reason: None,
        message: message.into(),
    }
}

pub type Fn1<'f, A, B> = dyn Fn(&A) -> Option<B> + 'f;

pub type TemporaryTableDescriber<'f> =
    dyn Fn(&str, &IndexSet<TableRef>, &str) -> Option<Vec<TableFieldSchema>> + 'f;

// Java golden files write sets sorted by their JSON text, so the port does the same.
fn sorted<T: Serialize, S: Serializer>(set: &IndexSet<T>, s: S) -> Result<S::Ok, S::Error> {
    let mut items = Vec::with_capacity(set.len());
    for v in set {
        items.push((serde_json::to_string(v).map_err(serde::ser::Error::custom)?, v));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    s.collect_seq(items.into_iter().map(|(_, v)| v))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableRef {
    pub dataset_id: String,
    pub table_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TableFieldSchema {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<TableFieldSchema>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct InfoRef {
    pub view: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

pub const INFORMATION_SCHEMA: &str = "_floci_information_schema";

impl InfoRef {
    pub fn staged_name(&self) -> String {
        let scope = match &self.dataset {
            Some(d) => format!("ds_{d}"),
            None => format!("region_{}", self.region.as_deref().unwrap_or("us")),
        };
        let scope: String = scope
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .collect();
        format!("{}__{scope}", self.view.to_lowercase())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Translation {
    pub sql: String,
    #[serde(serialize_with = "sorted")]
    pub tables: IndexSet<TableRef>,
    #[serde(serialize_with = "sorted")]
    pub information_schema: IndexSet<InfoRef>,
    pub needs_unicode_case_fold: bool,
    pub duplicate_output_names: Vec<String>,
    pub missing_struct_fields: Vec<MissingStructField>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_by_field_paths: Option<OrderByFieldPaths>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_by_types: Option<OrderByTypes>,
}

impl Translation {
    pub fn new(
        sql: String,
        tables: IndexSet<TableRef>,
        information_schema: IndexSet<InfoRef>,
        needs_unicode_case_fold: bool,
    ) -> Self {
        Self {
            sql,
            tables,
            information_schema,
            needs_unicode_case_fold,
            duplicate_output_names: vec![],
            missing_struct_fields: vec![],
            order_by_field_paths: None,
            order_by_types: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingStructField {
    pub alias: String,
    pub field: String,
    pub outermost: bool,
    #[serde(serialize_with = "sorted")]
    pub anonymous_fields: IndexSet<Vec<String>>,
    pub parents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderByFieldPaths {
    pub sql_without_order_by: String,
    pub paths: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderByTypes {
    pub items: Vec<OrderByItem>,
    pub typing_sql: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OrderByItem {
    pub position: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptTranslation {
    pub sql: String,
    pub setup_sql: String,
    #[serde(serialize_with = "sorted")]
    pub tables: IndexSet<TableRef>,
    #[serde(serialize_with = "sorted")]
    pub information_schema: IndexSet<InfoRef>,
    pub needs_unicode_case_fold: bool,
    pub duplicate_output_names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_statement: Option<Statement>,
    pub missing_struct_fields: Vec<MissingStructField>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_by_field_paths: Option<OrderByFieldPaths>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_by_types: Option<OrderByTypes>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum ScriptItem {
    SqlItem {
        sql: String,
    },
    IfBlock {
        condition: String,
        #[serde(rename = "whenTrue")]
        when_true: Vec<ScriptItem>,
        #[serde(rename = "whenFalse")]
        when_false: Vec<ScriptItem>,
    },
    BeginBlock {
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        items: Vec<ScriptItem>,
    },
    WhileBlock {
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        condition: String,
        items: Vec<ScriptItem>,
    },
    LoopBlock {
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        items: Vec<ScriptItem>,
    },
    RepeatBlock {
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        condition: String,
        items: Vec<ScriptItem>,
    },
    ForBlock {
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        variable: String,
        query: String,
        items: Vec<ScriptItem>,
    },
    CaseBlock {
        #[serde(skip_serializing_if = "Option::is_none")]
        expression: Option<String>,
        branches: Vec<CaseWhen>,
        #[serde(skip_serializing_if = "Option::is_none")]
        otherwise: Option<Vec<ScriptItem>>,
    },
    LoopControl {
        #[serde(rename = "continueLoop")]
        continue_loop: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CaseWhen {
    pub condition: String,
    pub items: Vec<ScriptItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProceduralScript {
    pub items: Vec<ScriptItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StatementKind {
    Query,
    Insert,
    Update,
    Delete,
    Merge,
    Truncate,
    CreateTable,
    CreateView,
    DropTable,
    DropView,
    CreateSchema,
    DropSchema,
    AlterTable,
    AlterView,
    CreateTableFunction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartitionExpression {
    IngestionTime,
    BareDate,
    Date,
    TimestampTrunc,
    DatetimeTrunc,
    DateTrunc,
    RangeBucket,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statement {
    pub kind: StatementKind,
    pub statement_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<TableRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dataset_target: Option<String>,
    pub or_replace: bool,
    pub if_not_exists: bool,
    pub if_exists: bool,
    pub cascade: bool,
    pub materialized: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query_sql: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<TableFieldSchema>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<IndexMap<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_source: Option<TableRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_partitioning: Option<IndexMap<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range_partitioning: Option<IndexMap<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partition_expression: Option<PartitionExpression>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clustering_fields: Option<Vec<String>>,
    pub query_first_parameter: i32,
}

impl Statement {
    #[expect(clippy::too_many_arguments, reason = "mirrors the Java record constructor")]
    pub fn new(
        kind: StatementKind,
        statement_type: impl Into<String>,
        target: Option<TableRef>,
        dataset_target: Option<String>,
        or_replace: bool,
        if_not_exists: bool,
        if_exists: bool,
        cascade: bool,
        materialized: bool,
        query_sql: Option<String>,
        columns: Option<Vec<TableFieldSchema>>,
    ) -> Self {
        Self {
            kind,
            statement_type: statement_type.into(),
            target,
            dataset_target,
            or_replace,
            if_not_exists,
            if_exists,
            cascade,
            materialized,
            query_sql,
            columns,
            options: None,
            copy_source: None,
            time_partitioning: None,
            range_partitioning: None,
            partition_expression: None,
            clustering_fields: None,
            query_first_parameter: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemporaryTableDefinition {
    pub name: String,
    pub fields: Vec<TableFieldSchema>,
    pub or_replace: bool,
    pub if_not_exists: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemporaryFunctionDefinition {
    pub name: String,
    pub or_replace: bool,
    pub if_not_exists: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemporaryTableDrop {
    pub name: String,
    pub if_exists: bool,
    pub session_qualified: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionExpression {
    pub sql: String,
    pub first_parameter: i32,
    pub parameter_count: i32,
}

#[derive(Debug, Default)]
pub struct QueryParameters {
    pub parameters: Vec<serde_json::Map<String, Value>>,
    pub positional: bool,
    pub next_positional: Cell<i32>,
}

impl QueryParameters {
    pub fn new(parameters: Vec<serde_json::Map<String, Value>>, parameter_mode: Option<&str>) -> Self {
        Self {
            parameters,
            positional: parameter_mode.is_some_and(|m| m.eq_ignore_ascii_case("POSITIONAL")),
            next_positional: Cell::new(0),
        }
    }

    pub fn none() -> Self {
        Self::default()
    }
}

/// Java `IdentityHashMap`: keyed by the `Rc`'s address, holding a clone so the address is not reused.
#[derive(Debug)]
pub struct IdMap<K, V>(HashMap<usize, (Rc<K>, V)>);

impl<K, V> Default for IdMap<K, V> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K, V> IdMap<K, V> {
    fn key(k: &Rc<K>) -> usize {
        Rc::as_ptr(k) as *const () as usize
    }

    pub fn get(&self, k: &Rc<K>) -> Option<&V> {
        self.0.get(&Self::key(k)).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, k: &Rc<K>) -> Option<&mut V> {
        self.0.get_mut(&Self::key(k)).map(|(_, v)| v)
    }

    pub fn insert(&mut self, k: &Rc<K>, v: V) -> Option<V> {
        self.0.insert(Self::key(k), (k.clone(), v)).map(|(_, v)| v)
    }

    pub fn remove(&mut self, k: &Rc<K>) -> Option<V> {
        self.0.remove(&Self::key(k)).map(|(_, v)| v)
    }

    pub fn contains_key(&self, k: &Rc<K>) -> bool {
        self.0.contains_key(&Self::key(k))
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[derive(Debug, Clone)]
pub struct RenamedPath {
    pub alias: String,
    pub names: i32,
}

#[derive(Debug, Clone)]
pub struct MergeScope {
    pub names: IndexSet<String>,
    pub columns: Option<IndexSet<String>>,
    pub complete: bool,
}

#[derive(Debug, Clone)]
pub struct CteScope {
    pub name: String,
    pub start: Tok,
    pub end: Option<Tok>,
}

pub type StructFields = Rc<std::cell::RefCell<IndexMap<String, Vec<Tok>>>>;

pub struct Translator<'a> {
    pub project_id: Option<String>,
    pub job_project_id: Option<String>,
    pub default_dataset_id: Option<String>,
    pub parameters: &'a QueryParameters,
    pub temporary_tables: IndexSet<String>,
    pub cte_scopes: Vec<CteScope>,
    pub struct_star_taken_names: IndexSet<String>,
    pub struct_star_column_scopes: IndexSet<i32>,
    pub tables: IndexSet<TableRef>,
    pub information_schema: IndexSet<InfoRef>,
    pub offset_value_columns: IdMap<Token, String>,
    pub generated_unnest_alias: i32,
    pub generated_derived_table_alias: i32,
    pub generated_concat_alias: i32,
    pub generated_initcap_name: i32,
    pub generated_any_value_name: i32,
    pub needs_unicode_case_fold: bool,
    pub missing_struct_fields: Vec<MissingStructField>,
    pub renamed_paths: IdMap<Token, RenamedPath>,
    pub anonymous_struct_fields: IdMap<std::cell::RefCell<IndexMap<String, Vec<Tok>>>, IndexSet<Vec<String>>>,
    pub float_literals: IdMap<Token, ()>,
    pub query_result: bool,
    pub scalar_udf_body: bool,
    pub scalar_udf_named_table_source: bool,
    pub scalar_udf_parameter_aliases: IndexMap<String, String>,
    pub numeric_udf_parameters: IndexSet<String>,
    pub numeric_function_parameters: IndexMap<String, Vec<bool>>,
    pub tokens: Vec<Tok>,
    pub merge_unnest_source: Option<Tok>,
    pub merge_unnest_name: Option<String>,
    pub merge_unnest_alias: Option<String>,
    pub columns_of: &'a Fn1<'a, TableRef, IndexSet<String>>,
    pub fields_of: &'a Fn1<'a, TableRef, Vec<TableFieldSchema>>,
    pub top_level_output_names: Option<Vec<String>>,
    pub duplicate_output_names: Vec<String>,
    pub written_name_scopes: IndexSet<i32>,
    pub output_names_handled: bool,
    pub merge_source: Option<TableRef>,
    pub merge_scope: Option<MergeScope>,
}

pub fn no_columns(_: &TableRef) -> Option<IndexSet<String>> {
    None
}

pub fn no_fields(_: &TableRef) -> Option<Vec<TableFieldSchema>> {
    None
}

impl<'a> Translator<'a> {
    pub fn new(
        project_id: Option<&str>,
        job_project_id: Option<&str>,
        default_dataset_id: Option<&str>,
        parameters: &'a QueryParameters,
        temporary_tables: IndexSet<String>,
    ) -> Self {
        Self {
            project_id: project_id.map(str::to_string),
            job_project_id: job_project_id.map(str::to_string),
            default_dataset_id: default_dataset_id.map(str::to_string),
            parameters,
            temporary_tables,
            cte_scopes: vec![],
            struct_star_taken_names: IndexSet::new(),
            struct_star_column_scopes: IndexSet::new(),
            tables: IndexSet::new(),
            information_schema: IndexSet::new(),
            offset_value_columns: IdMap::default(),
            generated_unnest_alias: 0,
            generated_derived_table_alias: 0,
            generated_concat_alias: 0,
            generated_initcap_name: 0,
            generated_any_value_name: 0,
            needs_unicode_case_fold: false,
            missing_struct_fields: vec![],
            renamed_paths: IdMap::default(),
            anonymous_struct_fields: IdMap::default(),
            float_literals: IdMap::default(),
            query_result: false,
            scalar_udf_body: false,
            scalar_udf_named_table_source: false,
            scalar_udf_parameter_aliases: IndexMap::new(),
            numeric_udf_parameters: IndexSet::new(),
            numeric_function_parameters: IndexMap::new(),
            tokens: vec![],
            merge_unnest_source: None,
            merge_unnest_name: None,
            merge_unnest_alias: None,
            columns_of: &no_columns,
            fields_of: &no_fields,
            top_level_output_names: None,
            duplicate_output_names: vec![],
            written_name_scopes: IndexSet::new(),
            output_names_handled: false,
            merge_source: None,
            merge_scope: None,
        }
    }
}
