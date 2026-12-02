//! # rltbl/relatable
//!
//! This is [relatable](crate) (rltbl::[web](crate::web)).

use crate::{
    self as rltbl,
    core::ServerAuth,
    site::{Page, Selection},
};
use rltbl::{
    cli::Cli,
    core::{Relatable, RelatableBuilder, RelatableError, RowID},
    result_set::ResultSet,
    row::Row,
    select::{joined_query, Filter, Format, QueryParams, Select},
    user::Cursor,
};
use rltbl_db::JsonRow;
use serde::{Deserialize, Serialize};
use tabld::model::CLASS;

use std::io::Write;

use anyhow::{anyhow, Result};
use axum::{
    body::Body,
    extract::{Json as ExtractJson, Path, Query, State},
    http::header,
    http::{HeaderMap, Response, StatusCode},
    response::{Html, IntoResponse, Json, Redirect},
    routing::{get, post},
    Form, Router,
};
use axum_session::{Session, SessionConfig, SessionLayer, SessionNullPool, SessionStore};
use indexmap::{IndexMap, IndexSet};
use minijinja::context;
use serde_json::{json, to_string_pretty, Value as JsonValue};
use std::sync::Arc;
use tokio::net::TcpListener;
use tower_service::Service;

fn forbid() -> Response<Body> {
    (StatusCode::FORBIDDEN, Html(format!("403 Forbidden"))).into_response()
}

fn get_401(error: &anyhow::Error) -> Response<Body> {
    tracing::error!("401 {error:?}");
    (
        StatusCode::UNAUTHORIZED,
        Html(format!("401 Unauthorized: {error}")),
    )
        .into_response()
}

fn get_404(error: &anyhow::Error) -> Response<Body> {
    tracing::error!("404 {error:?}");
    (
        StatusCode::NOT_FOUND,
        Html(format!("404 Not Found: {error}")),
    )
        .into_response()
}

fn get_500(error: &anyhow::Error) -> Response<Body> {
    tracing::error!("500 {error:?}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Html(format!("500 Internal Server Error: {error}")),
    )
        .into_response()
}

async fn get_root(
    State(rltbl): State<Arc<Relatable>>,
    Query(query_params): Query<QueryParams>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("request root {query_params:?}");

    if rltbl.server_auth == ServerAuth::Token {
        if let Some(token) = query_params.get("token") {
            if token == &rltbl.server_token {
                // println!("Setting user to {}", rltbl.server_user);
                session.set("username", rltbl.server_user.clone());
            }
        }
    }

    // Display a welcome message
    if let Ok(welcome) = std::env::var("RLTBL_WELCOME") {
        let username = get_username(&rltbl, &header_map, &session).unwrap_or_default();
        let site = rltbl.get_site(&username).await;
        let page = Page::default();
        let context = json!({
            "site": site,
            "page": page,
            "message": welcome,
        });
        return match rltbl.render(&format!("page.html"), context) {
            Ok(html) => Html(html).into_response(),
            Err(error) => get_500(&error),
        };
    }

    // Otherwise, redirect to the table table.
    let table = match rltbl
        .pool
        .query(r#"SELECT "table" FROM "table" ORDER BY _order LIMIT 1"#, ())
        .await
    {
        Ok(db_rows) => match db_rows.value() {
            Ok(db_value) => db_value.to_string(),
            Err(_) => "table".to_string(),
        },
        Err(_) => "table".to_string(),
    };
    Redirect::permanent(format!("{}/table/{table}", rltbl.root).as_str()).into_response()
}

async fn main_js() -> impl IntoResponse {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "text/javascript".parse().unwrap());
    (headers, include_str!("resources/main.js"))
}

async fn main_css() -> impl IntoResponse {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "text/css".parse().unwrap());
    (headers, include_str!("resources/main.css"))
}

async fn respond(
    rltbl: &Relatable,
    format: &Format,
    template: &str,
    content: &JsonValue,
) -> Response<Body> {
    let response = match format {
        Format::Html | Format::Default => {
            match rltbl.render(&format!("{template}.html"), content) {
                Ok(html) => Html(html).into_response(),
                Err(error) => {
                    tracing::error!("{error:?}");
                    return get_500(&error);
                }
            }
        }
        Format::PrettyJson => {
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
            (headers, to_string_pretty(content).unwrap_or_default()).into_response()
        }
        Format::Json | Format::ValueJson => Json(content).into_response(),
        Format::Csv => get_500(
            &RelatableError::FormatError(
                "CSV format should be handled before `respond()`".to_string(),
            )
            .into(),
        ),
        Format::Tsv => get_500(
            &RelatableError::FormatError(
                "TSV format should be handled before `respond()`".to_string(),
            )
            .into(),
        ),
    };
    response
}

fn respond_csv(result: ResultSet) -> Response<Body> {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "text/csv".parse().unwrap());
    (headers, result.to_csv()).into_response()
}

fn respond_tsv(result: ResultSet) -> Response<Body> {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        "text/tab-separated-values".parse().unwrap(),
    );
    (headers, result.to_tsv()).into_response()
}

/// Get the username according to Relatable's configured ServerAuth.
fn get_username(
    rltbl: &Relatable,
    header_map: &HeaderMap,
    session: &Session<SessionNullPool>,
) -> Result<String> {
    match rltbl.server_auth {
        ServerAuth::None => Err(anyhow!("running in readonly mode")),
        ServerAuth::Local => Ok(rltbl.server_user.clone()),
        ServerAuth::Token => match session.get("username") {
            Some(username) => Ok(username),
            None => Err(anyhow!("running in token mode: no user session")),
        },
        ServerAuth::XUser => match header_map.get("X-User") {
            Some(username) => match username.to_str() {
                Ok(username) => Ok(username.to_string()),
                Err(_) => Err(anyhow!("running in X-User mode: invalid X-User header")),
            },
            None => Err(anyhow!("running in X-User mode: no X-User header")),
        },
    }
}

/// Update the ResultSet with more UI information.
fn result_to_json(result: &ResultSet, base: &str) -> JsonValue {
    let mut result_json = json!(result);
    for filter_json in result_json
        .get_mut("select")
        .and_then(|s| s.as_object_mut())
        .and_then(|s| s.get_mut("filters"))
        .and_then(|s| s.as_array_mut())
        .unwrap()
    {
        let filter: Filter = serde_json::from_value(filter_json.clone()).unwrap();
        let filter_json = filter_json.as_object_mut().unwrap();
        filter_json.insert("display".to_string(), json!(filter.to_string()));
        let mut without_select = result.select.clone();
        without_select.filters = without_select
            .filters
            .into_iter()
            .filter(|f| *f != filter)
            .collect();
        filter_json.insert(
            "clear".to_string(),
            json!(&without_select
                .to_url(&base, &Format::Default)
                .unwrap_or_default()),
        );
    }
    result_json
}

async fn get_table(
    State(rltbl): State<Arc<Relatable>>,
    Path(path): Path<String>,
    Query(query_params): Query<QueryParams>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    // tracing::info!("get_table({rltbl:?}, {path}, {query_params:?})");

    let base = format!("{}/table", rltbl.root);

    // Allow any user or anonymous.
    let username = get_username(&rltbl, &header_map, &session).unwrap_or_default();
    if username.trim() != "" {
        rltbl.user_table().get_or_insert(&username).await;
    }

    let selection: Option<Selection> = query_params
        .get("selection")
        .and_then(|v| v.clone().try_into().ok());

    let select = Select::from_path_and_query(&path, &query_params, &rltbl).await;
    let format = match Format::try_from(&path) {
        Ok(format) => format,
        Err(error) => return get_404(&error),
    };
    let result = match rltbl.fetch(&select).await {
        Ok(result) => result,
        Err(error) => return get_500(&error),
    };
    match format {
        Format::Csv => return respond_csv(result),
        Format::Tsv => return respond_tsv(result),
        _ => (),
    }
    let site = rltbl.get_site(&username).await;

    let mut page = select
        .to_page(&rltbl.root, "table", "", "", &[], &[])
        .unwrap_or_default();
    // Find the selection
    if matches!(format, Format::Html | Format::Default) {
        if let Some(selection) = selection {
            page.selection = Page::find_selection(&rltbl, &result, &selection)
                .await
                .unwrap_or((-1, -1));
        }
    }
    page.editable = rltbl.is_editable(&username, &select.table_name);

    let result_json = result_to_json(&result, &base);
    let content = json!({
        "site": site,
        "page": page,
        "result": result_json
    });
    respond(&rltbl, &format, "table", &content).await
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct UserUpdate {
    row: RowID,
    column: String,
    value: String,
}

async fn post_table(
    State(rltbl): State<Arc<Relatable>>,
    Path(path): Path<String>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
    ExtractJson(update): ExtractJson<UserUpdate>,
) -> Response<Body> {
    tracing::info!("post_table([rltbl], {path}, {update:?})");
    if rltbl.readonly {
        return forbid().into();
    }

    let username = match get_username(&rltbl, &header_map, &session) {
        Ok(username) => username,
        Err(error) => return get_401(&error),
    };
    if !rltbl.is_editable(&username, &path) {
        return get_404(&anyhow!("Not authorized to edit {path}"));
    }

    match rltbl
        .set_value(
            &username,
            &path,
            update.row,
            &update.column,
            &update.value.into(),
        )
        .await
    {
        Ok(history) => {
            let referer = referer(&rltbl, &header_map);
            match rltbl
                .history_table()
                .referer(history.history_id, &referer)
                .await
            {
                Ok(_) => return Redirect::temporary(&referer).into_response(),
                Err(error) => return get_500(&error),
            };
        }
        Err(error) => get_500(&error),
    }
}

async fn get_tableset(
    State(rltbl): State<Arc<Relatable>>,
    Path((tableset_name, path)): Path<(String, String)>,
    Query(query_params): Query<QueryParams>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::trace!("get_tableset({rltbl:?}, {tableset_name}, {path}, {query_params:?})");

    let base = format!("{}/tableset/{tableset_name}", rltbl.root);

    let format = match Format::try_from(&path) {
        Ok(format) => format,
        Err(error) => return get_404(&error),
    };

    let selection: Option<Selection> = query_params
        .get("selection")
        .and_then(|v| v.clone().try_into().ok());

    let original_select = Select::from_path_and_query(&path, &query_params, &rltbl).await;
    let mut select = original_select.clone();
    // tracing::info!("SELECT {select:?}",);

    // WARN: This is a hack for first draft of tree views.
    let mode = if tableset_name == "terminology" && select.table_name == "ontology" {
        select.table_name = "statement".to_string();
        select.select_column("subject");
        select.limit = 1;
        "tree"
    } else {
        "table"
    };

    if matches!(format, Format::ValueJson) {
        let sel = match joined_query(&rltbl, &tableset_name, &select).await {
            Ok(select) => select,
            Err(error) => match error.downcast_ref() {
                Some(RelatableError::ConfigError(e)) => match e.as_str() {
                    "empty tableset" => return Json(json!(0)).into_response(),
                    _ => return get_500(&error),
                },
                _ => {
                    return get_500(&error);
                }
            },
        };
        let value = match rltbl.count(&sel).await {
            Ok(count) => count,
            Err(error) => return get_500(&error),
        };
        return Json(value).into_response();
    }

    let mut result = match joined_query(&rltbl, &tableset_name, &select).await {
        Ok(sel) => match rltbl.fetch(&sel).await {
            Ok(result) => result,
            Err(error) => return get_500(&error),
        },
        Err(error) => match error.downcast_ref() {
            Some(RelatableError::ConfigError(e)) => match e.as_str() {
                "empty tableset" => {
                    let table = rltbl
                        .get_table_old(select.table_name.as_str())
                        .await
                        .unwrap();
                    // table.ensure_default_view_created(&rltbl).await.unwrap();
                    let columns = match rltbl.column_table().await {
                        Ok(ct) => match ct.get(&[&table.name]).await {
                            Ok(columns) => columns.into(),
                            Err(error) => return get_500(&error),
                        },
                        Err(error) => return get_500(&error),
                    };
                    ResultSet {
                        select: select.clone(),
                        table,
                        columns,
                        ..Default::default()
                    }
                }
                _ => return get_500(&error),
            },
            _ => {
                return get_500(&error);
            }
        },
    };

    result.select = original_select.clone();
    match format {
        Format::Csv => return respond_csv(result),
        Format::Tsv => return respond_tsv(result),
        _ => (),
    }

    // Allow any user or anonymous
    let username = get_username(&rltbl, &header_map, &session).unwrap_or_default();
    if username.trim() != "" {
        rltbl.user_table().get_or_insert(&username).await;
    }
    // tracing::info!("USERNAME {username}");

    let site = rltbl.get_site(&username).await;

    let sql = r#"SELECT * FROM "tableset" WHERE tableset = $1"#;
    let db_rows = match rltbl.pool.query(&sql, [&tableset_name]).await {
        Ok(rows) => rows,
        Err(error) => return get_500(&error.into()),
    };

    let mut tab_groups: IndexMap<String, IndexSet<String>> = IndexMap::new();
    let mut tab_group = None;
    for db_row in &db_rows.rows {
        let group = db_row
            .get("group")
            .unwrap()
            .as_str()
            .unwrap_or_default()
            .to_string();
        let table = db_row.get("table").unwrap().as_str().unwrap().to_string();
        if table == select.table_name {
            tab_group = Some(
                db_row
                    .get("group")
                    .unwrap()
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            );
        }
        tab_groups.entry(group).or_default().insert(table);
    }

    let tab_group = tab_group.unwrap_or_default();
    let tabs: Vec<String> = tab_groups
        .get(&tab_group)
        .unwrap()
        .iter()
        .cloned()
        .collect();
    let tab_groups: Vec<String> = if tab_group.is_empty() {
        Vec::new()
    } else {
        tab_groups.into_keys().collect()
    };
    let mut page = original_select
        .to_page(
            &rltbl.root,
            &format!("tableset/{tableset_name}"),
            &tableset_name,
            &tab_group,
            &tab_groups,
            &tabs,
        )
        .unwrap_or_default();
    page.editable = rltbl.is_editable(&username, &select.table_name);

    // Find the selection
    if matches!(format, Format::Html | Format::Default) {
        if let Some(selection) = selection {
            page.selection = Page::find_selection(&rltbl, &result, &selection)
                .await
                .unwrap_or((-1, -1));
        }
    }

    if mode == "tree" {
        // If there are no filters, display the owl:Ontology.
        let iri = if original_select.filters.is_empty() {
            CLASS.to_string()
        } else if let Some(iri) = query_params
            .get("statement.subject")
            .and_then(|s| s.strip_prefix("eq."))
        {
            iri.to_string()
        } else {
            match result.rows.first().and_then(|row| row.cells.get("subject")) {
                Some(subject) => subject.text.clone(),
                None => return get_500(&anyhow!("No term selected")),
            }
        };

        let output = match crate::tree::get_term(&rltbl, &select.table_name, &iri).await {
            Ok(result) => result,
            Err(message) => return get_404(&anyhow!(message)).into_response(),
        };

        let result_json = result_to_json(&result, &base);
        let content = json!({
            "site": site,
            "page": page,
            "result": result_json,
            "graph_name": select.table_name,
            "graph": output,
        });

        respond(&rltbl, &format, mode, &content).await
    } else {
        let result_json = result_to_json(&result, &base);
        let content = json!({
           "site": site,
           "page": page,
           "result": result_json,
        });
        respond(&rltbl, &format, mode, &content).await
    }
}

async fn post_sign_in(
    State(rltbl): State<Arc<Relatable>>,
    session: Session<SessionNullPool>,
    Form(form): Form<IndexMap<String, String>>,
) -> Response<Body> {
    tracing::info!("post_login({form:?})");
    let username = String::new();
    let username = form.get("username").unwrap_or(&username);
    session.set("username", username);
    rltbl.user_table().get_or_insert(username).await;

    match form.get("redirect") {
        Some(url) => Redirect::to(url).into_response(),
        None => Html(format!(
            r#"<p>Logged in as {username}</p>
            <form method="post">
            <input name="username" value="{username}"/>
            <input type="submit"/>
            </form>"#
        ))
        .into_response(),
    }
}

async fn post_sign_out(session: Session<SessionNullPool>) -> Response<Body> {
    tracing::debug!("post_logout()");
    session.set("username", "");

    Html(format!(
        r#"<p>Logged out</p>
        <form method="post">
        <input name="username" value=""/>
        <input type="submit"/>
        </form>"#
    ))
    .into_response()
}

async fn post_cursor(
    State(rltbl): State<Arc<Relatable>>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
    ExtractJson(cursor): ExtractJson<Cursor>,
) -> Response<Body> {
    let username = match get_username(&rltbl, &header_map, &session) {
        Ok(username) => username,
        Err(error) => return get_401(&error),
    };

    tracing::debug!("post_cursor({cursor:?}, {username})");
    match rltbl.user_table().update_cursor(&username, &cursor).await {
        Ok(_) => "Cursor updated".into_response(),
        Err(_) => "Cursor update failed".into_response(),
    }
}

async fn get_row_menu(
    State(rltbl): State<Arc<Relatable>>,
    Path((table_name, row_id)): Path<(String, RowID)>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("get_row_menu({table_name}, {row_id})");
    let username = get_username(&rltbl, &header_map, &session).unwrap_or_default();
    let site = rltbl.get_site(&username).await;
    let mut page = Page::default();
    page.editable = rltbl.is_editable(&username, &table_name);
    let table = match rltbl.get_table_old(&table_name).await {
        Ok(table) => table,
        Err(error) => return get_404(&error),
    };
    let row: Row = match rltbl
        .pool
        .query(
            &format!(r#"SELECT * FROM "{}" WHERE _id = $1"#, table.view,),
            [row_id],
        )
        .await
    {
        Ok(db_rows) => match db_rows.row() {
            Ok(db_row) => db_row.into(),
            Err(error) => return get_500(&error.into()),
        },
        Err(error) => return get_500(&error.into()),
    };
    match rltbl.render("row_menu.html", context! {site, page, table, row}) {
        Ok(html) => Html(html).into_response(),
        Err(error) => return get_500(&error),
    }
}

async fn get_column_menu(
    State(rltbl): State<Arc<Relatable>>,
    Path((table_name, column)): Path<(String, String)>,
    Query(query_params): Query<QueryParams>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("get_column_menu({table_name}, {column})");
    let username = get_username(&rltbl, &header_map, &session).unwrap_or_default();
    let select = Select::from_path_and_query(&table_name, &query_params, &rltbl).await;
    let mut operator = String::new();
    let mut value = String::new();
    let mut order = String::new();
    for filter in &select.filters {
        let c = filter.get_column();
        if c == column {
            operator = filter.get_operator();
            value = match filter.get_value() {
                Ok(value) => value,
                Err(error) => return get_500(&error),
            }
        }
    }
    for (c, o) in &select.order_by {
        if *c == column {
            order = format!("{o:?}");
        }
    }
    let site = rltbl.get_site(&username).await;
    match rltbl.render(
        "column_menu.html",
        context! {site, table_name, column, select, operator, value, order},
    ) {
        Ok(html) => Html(html).into_response(),
        Err(error) => {
            tracing::error!("{error:?}");
            return get_500(&error);
        }
    }
}
async fn get_cell_menu(
    State(rltbl): State<Arc<Relatable>>,
    Path((table_name, row_id, column)): Path<(String, RowID, String)>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("get_cell_menu({table_name}, {row_id}, {column})");
    let username = get_username(&rltbl, &header_map, &session).unwrap_or_default();
    let site = rltbl.get_site(&username).await;
    let mut page = Page::default();
    page.editable = rltbl.is_editable(&username, &table_name);
    let table = match rltbl.get_table_old(&table_name).await {
        Ok(table) => table,
        Err(error) => return get_404(&error),
    };
    let row: Row = match rltbl
        .pool
        .query(
            &format!(r#"SELECT * FROM "{}" WHERE _id = $1"#, table.view,),
            [row_id],
        )
        .await
    {
        Ok(db_rows) => match db_rows.row() {
            Ok(db_row) => db_row.into(),
            Err(error) => return get_500(&error.into()),
        },
        Err(error) => return get_500(&error.into()),
    };
    let cell = row.cells.get(&column);
    match rltbl.render(
        "cell_menu.html",
        context! {site, page, table, row, column, cell},
    ) {
        Ok(html) => Html(html).into_response(),
        Err(error) => {
            tracing::error!("{error:?}");
            return get_500(&error);
        }
    }
}

async fn get_cell_options(
    State(rltbl): State<Arc<Relatable>>,
    Path((table, row_id, column)): Path<(String, RowID, String)>,
    Query(query_params): Query<QueryParams>,
) -> Response<Body> {
    tracing::info!("get_cell_option({table}, {row_id}, {column}, {query_params:?})");
    let input = match query_params.get("input") {
        Some(input) => input,
        None => &String::new(),
    };
    let statement = format!(
        r#"SELECT DISTINCT "{column}" AS "value" FROM "{table}"
           WHERE "{column}" LIKE '%{input}%' AND "{column}" != ''
           LIMIT 20"#
    );
    let values: Vec<JsonValue> = rltbl
        .pool
        .query(&statement, ())
        .await
        .expect("Get column values")
        .rows
        .iter()
        .filter_map(|row| match row.get("value") {
            Some(value) => {
                let value = value.to_string();
                Some(json!({
                    "value": value,
                    "label": value,
                }))
            }
            None => None,
        })
        .collect();
    Json(json!(values)).into_response()
}

async fn previous_row_id(rltbl: &Relatable, table: &str, row_id: &RowID) -> RowID {
    let sql = format!(
        r#"SELECT "_id", MAX("_order")
        FROM "{table}_union"
        WHERE "_order" < (SELECT "_order" FROM "{table}_union" WHERE _id = $1)
        LIMIT 1"#,
    );
    rltbl
        .pool
        .query(&sql, [*row_id])
        .await
        .unwrap_or_default()
        .rows
        .first()
        .and_then(|row| row.get("_id").and_then(|i| i.as_i32()))
        .unwrap_or_default()
}

/// Get the HTTP referer header, or the site root.
fn referer(rltbl: &Relatable, header_map: &HeaderMap) -> String {
    header_map
        .get("referer")
        .and_then(|v| v.to_str().ok())
        .unwrap_or(&rltbl.root)
        .to_string()
}

async fn add_row_before(
    State(rltbl): State<Arc<Relatable>>,
    Path((table, row_id)): Path<(String, RowID)>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("add_row_before({table}, {row_id})");

    let username = match get_username(&rltbl, &header_map, &session) {
        Ok(username) => username,
        Err(error) => return get_401(&error),
    };

    let after_id = previous_row_id(&rltbl, &table, &row_id).await;
    let referer = referer(&rltbl, &header_map);
    return add_row(&rltbl, &username, &table, Some(after_id), &referer).await;
}

async fn add_row_after(
    State(rltbl): State<Arc<Relatable>>,
    Path((table, row_id)): Path<(String, RowID)>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("add_row_after({table}, {row_id})");

    let username = match get_username(&rltbl, &header_map, &session) {
        Ok(username) => username,
        Err(error) => return get_401(&error),
    };

    let referer = referer(&rltbl, &header_map);
    return add_row(&rltbl, &username, &table, Some(row_id), &referer).await;
}

async fn add_row_end(
    State(rltbl): State<Arc<Relatable>>,
    Path(table): Path<String>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("add_row_end({table})");

    let username = match get_username(&rltbl, &header_map, &session) {
        Ok(username) => username,
        Err(error) => return get_401(&error),
    };

    let referer = referer(&rltbl, &header_map);
    return add_row(&rltbl, &username, &table, None, &referer).await;
}

async fn add_row(
    rltbl: &Relatable,
    username: &str,
    table: &str,
    after_id: Option<RowID>,
    referer: &str,
) -> Response<Body> {
    tracing::debug!("add_row({username}, {table}, {after_id:?})");
    if rltbl.readonly {
        return forbid().into();
    }
    if !rltbl.is_editable(&username, &table) {
        return get_404(&anyhow!("Not authorized to edit {table}"));
    }

    let json_row = JsonRow::new();
    match rltbl.add_row(&username, &table, after_id, &json_row).await {
        Ok(mut history) => {
            history.referer = referer.to_string();
            match rltbl
                .history_table()
                .referer(history.history_id, &referer)
                .await
            {
                Ok(_) => {
                    let url = history.to_url(&rltbl).await.unwrap_or(rltbl.root.clone());
                    Redirect::temporary(&url).into_response()
                }
                Err(error) => return get_500(&error),
            }
        }
        Err(error) => return get_500(&error),
    }
}

async fn delete_row(
    State(rltbl): State<Arc<Relatable>>,
    Path((table, row_id)): Path<(String, RowID)>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("delete_row({table}, {row_id})");

    let username = match get_username(&rltbl, &header_map, &session) {
        Ok(username) => username,
        Err(error) => return get_401(&error),
    };
    if !rltbl.is_editable(&username, &table) {
        return get_404(&anyhow!("Not authorized to edit {table}"));
    }

    match rltbl.delete_row(&username, &table, row_id).await {
        Ok(mut history) => {
            let referer = referer(&rltbl, &header_map);
            history.referer = referer.clone();
            match rltbl
                .history_table()
                .referer(history.history_id, &referer)
                .await
            {
                Ok(_) => {
                    let url = history.to_url(&rltbl).await.unwrap_or(rltbl.root.clone());
                    Redirect::temporary(&url).into_response()
                }
                Err(error) => return get_500(&error),
            }
        }
        Err(error) => return get_500(&error),
    }
}

async fn undo(
    State(rltbl): State<Arc<Relatable>>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("undo(), {header_map:#?}");

    let username = match get_username(&rltbl, &header_map, &session) {
        Ok(username) => username,
        Err(error) => return get_401(&error),
    };

    let referer = header_map
        .get("referer")
        .and_then(|v| v.to_str().ok())
        .unwrap_or(&rltbl.root);

    match rltbl.undo(&username).await {
        Ok(result) => match result {
            Some(history) => {
                let original = rltbl.original_history(&history).await.unwrap_or_default();
                let url = original.to_url(&rltbl).await.unwrap_or(rltbl.root.clone());
                Redirect::temporary(&url).into_response()
            }
            None => Redirect::temporary(referer).into_response(),
        },
        Err(error) => get_500(&error),
    }
}

async fn redo(
    State(rltbl): State<Arc<Relatable>>,
    session: Session<SessionNullPool>,
    header_map: HeaderMap,
) -> Response<Body> {
    tracing::info!("redo(), {header_map:#?}");

    let username = match get_username(&rltbl, &header_map, &session) {
        Ok(username) => username,
        Err(error) => return get_401(&error),
    };

    let referer = header_map
        .get("referer")
        .and_then(|v| v.to_str().ok())
        .unwrap_or(&rltbl.root);

    match rltbl.redo(&username).await {
        Ok(result) => match result {
            Some(history) => {
                let original = rltbl.original_history(&history).await.unwrap_or_default();
                let url = original.to_url(&rltbl).await.unwrap_or(rltbl.root.clone());
                Redirect::temporary(&url).into_response()
            }
            None => Redirect::temporary(referer).into_response(),
        },
        Err(error) => get_500(&error),
    }
}

pub async fn build_app(shared_state: Arc<Relatable>) -> Router {
    let session_config = SessionConfig::default();
    let session_store = SessionStore::<SessionNullPool>::new(None, session_config)
        .await
        .unwrap();
    Router::new()
        .route("/", get(get_root))
        .route("/static/main.js", get(main_js))
        .route("/static/main.css", get(main_css))
        .route("/sign-in", post(post_sign_in))
        .route("/sign-out", post(post_sign_out))
        .route("/cursor", post(post_cursor))
        .route("/table/{*path}", get(get_table).post(post_table))
        .route("/tableset/{tableset_name}/{*path}", get(get_tableset))
        .route("/row-menu/{table_name}/{row_id}", get(get_row_menu))
        .route("/column-menu/{table_name}/{column}", get(get_column_menu))
        .route(
            "/cell-menu/{table_name}/{row_id}/{column}",
            get(get_cell_menu),
        )
        .route(
            "/cell-options/{table}/{row_id}/{column}",
            get(get_cell_options),
        )
        .route("/add-row/{table}", get(add_row_end))
        .route("/add-row-before/{table}/{row_id}", get(add_row_before))
        .route("/add-row-after/{table}/{row_id}", get(add_row_after))
        .route("/delete-row/{table}/{row_id}", get(delete_row))
        .route("/undo", get(undo))
        .route("/redo", get(redo))
        .layer(SessionLayer::new(session_store))
        .with_state(shared_state)
}

pub async fn app(rltbl: Relatable, host: &str, port: &u16, timeout: &usize) -> Result<String> {
    let auth = rltbl.server_auth.clone();
    let user = rltbl.server_user.clone();
    let token = rltbl.server_token.clone();

    let shared_state = Arc::new(rltbl);

    let app = build_app(shared_state).await;

    // Create a `TcpListener` using tokio.
    let addr = format!("{host}:{port}");
    let listener = TcpListener::bind(&addr).await.expect("valid TCP address");
    let address = format!("http://{}", listener.local_addr()?);
    let url = match auth {
        ServerAuth::Token => format!("{address}/?token={token}"),
        _ => address.clone(),
    };
    let message = match auth {
        ServerAuth::None => format!("read-only mode:"),
        ServerAuth::Local => {
            format!("single-user mode for '{user}' with no authentication:")
        }
        ServerAuth::Token => {
            format!("single-user mode for '{user}' with token authentication:")
        }
        ServerAuth::XUser => format!("multi-user mode trusting X-User header:"),
    };
    println!("Running Relatable server in {message}\n    {url}");

    // Open the URL in a local browser
    if host == "localhost" && *port == 0 && *timeout == 0 {
        match auth {
            ServerAuth::None | ServerAuth::Local | ServerAuth::Token => {
                open::that(url)?;
            }
            _ => (),
        };
    }

    // Run the server with graceful shutdown
    if *timeout == 0 {
        println!("Press Control-C to quit.");
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_on_signal())
            .await
            .unwrap();
    } else {
        println!("Running server for {timeout}s.");
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_on_timeout(*timeout))
            .await
            .unwrap();
    }

    Ok("Stopping Relatable server...".into())
}

pub async fn serve(cli: &Cli, host: &str, port: &u16, timeout: &usize) -> Result<()> {
    tracing::debug!("serve({host}, {port})");
    let rltbl = RelatableBuilder::from_cli(cli).build().await?;
    app(rltbl, host, port, timeout).await?;
    Ok(())
}

async fn shutdown_on_timeout(timeout: usize) {
    std::thread::sleep(std::time::Duration::from_secs(timeout as u64));

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    let _ = terminate;
}

// From https://github.com/tokio-rs/axum/blob/main/examples/graceful-shutdown/src/main.rs
async fn shutdown_on_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

// Read CGI variables from the environment,
// and read STDIN in the case of POST,
// then handle the request,
// and send the HTTP response to STDOUT.
pub async fn serve_cgi() {
    let request_method = std::env::var("REQUEST_METHOD").unwrap_or("GET".to_string());
    let path_info = std::env::var("PATH_INFO").unwrap_or("/".to_string());
    let query_string = std::env::var("QUERY_STRING").unwrap_or_default();
    let query_string = query_string.trim();
    let uri = if query_string == "" {
        path_info
    } else {
        format!("{path_info}?{query_string}")
    };
    let body = if request_method == "POST" {
        std::io::stdin()
            .lines()
            .map(|l| l.unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        String::new()
    };

    let request = axum::http::Request::builder()
        .method(request_method.as_str())
        .uri(uri)
        .header("Accept", std::env::var("HTTP_ACCEPT").unwrap_or_default())
        .header(
            "Content-Type",
            std::env::var("CONTENT_TYPE").unwrap_or_default(),
        )
        .header(
            "Content-Length",
            std::env::var("CONTENT_LENGTH").unwrap_or_default(),
        )
        .body(body)
        .unwrap();
    tracing::debug!("REQUEST {request:?}");

    let rltbl = RelatableBuilder::new()
        .env()
        .build()
        .await
        .expect("Database connection");
    let shared_state = Arc::new(rltbl);
    let mut router = build_app(shared_state).await;
    let response = router.call(request).await;
    tracing::debug!("RESPONSE {response:?}");

    let result = serialize_response(response.unwrap()).await;
    std::io::stdout()
        .write_all(&result)
        .expect("Write to STDOUT");
}

// From https://github.com/amandasaurus/rust-cgi/blob/main/src/lib.rs
// Turn a Response into an HTTP response as bytes.
async fn serialize_response(response: Response<Body>) -> Vec<u8> {
    let mut output = String::new();
    output.push_str("Status: ");
    output.push_str(response.status().as_str());
    if let Some(reason) = response.status().canonical_reason() {
        output.push_str(" ");
        output.push_str(reason);
    }
    output.push_str("\n");

    {
        let headers = response.headers();
        let mut keys: Vec<&http::header::HeaderName> = headers.keys().collect();
        keys.sort_by_key(|h| h.as_str());
        for key in keys {
            output.push_str(key.as_str());
            output.push_str(": ");
            output.push_str(headers.get(key).unwrap().to_str().unwrap());
            output.push_str("\n");
        }
    }

    output.push_str("\n");

    let mut output = output.into_bytes();

    let (_, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX)
        .await
        .expect("Read from response body");
    output.append(&mut bytes.to_vec());

    output
}
