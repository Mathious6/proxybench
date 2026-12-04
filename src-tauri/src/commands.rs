use std::net::Ipv4Addr;
use std::path::PathBuf;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::export::{self, ExportFormat, Exported, FormatSheet};
use crate::import;
use crate::inventory;
use crate::notes::Notes;
use crate::owner::{OwnerName, Webhook};
use crate::settings::{Settings, SettingsSheet};
use crate::state::AppState;
use crate::subnet::Subnet;
use crate::tag::Tag;
use crate::wire::{ImportReport, OwnerBook, RunProgress, RunSummary, SubnetRow, WebhookEdit};
use crate::workflow;

const PROGRESS_EVENT: &str = "run-progress";
const LOCATED_EVENT: &str = "countries-located";

#[tauri::command]
pub async fn rows(app: AppHandle) -> Result<Vec<SubnetRow>, String> {
    off_main(&app, |state| state.rows()).await
}

#[tauri::command]
pub async fn import_paths(paths: Vec<String>, app: AppHandle) -> Result<ImportReport, String> {
    let imported = off_main(&app, move |state| import::import(state, &paths)).await?;
    locate_in_background(&app, imported.unlocated);
    Ok(imported.report)
}

#[tauri::command]
pub async fn set_tags(
    cidr: String,
    tags: Vec<String>,
    app: AppHandle,
) -> Result<Vec<String>, String> {
    let subnet = Subnet::parse_cidr(&cidr).ok_or("Unknown subnet.")?;
    let tags: Vec<Tag> = tags.iter().filter_map(|raw| Tag::parse(raw)).collect();
    off_main(&app, move |state| {
        state.update_notes(|notes| {
            notes.set_tags(subnet, tags);
            Ok(notes
                .tags(subnet)
                .iter()
                .map(|tag| tag.as_str().to_string())
                .collect())
        })
    })
    .await
}

#[tauri::command]
pub async fn owners(app: AppHandle) -> Result<OwnerBook, String> {
    off_main(&app, |state| state.owner_book()).await
}

#[tauri::command]
pub async fn add_owner(
    name: String,
    webhook: Option<String>,
    app: AppHandle,
) -> Result<OwnerBook, String> {
    let name = OwnerName::parse(&name)?;
    let webhook = webhook
        .filter(|raw| !raw.trim().is_empty())
        .map(|raw| Webhook::parse(&raw))
        .transpose()?;
    change_owners(&app, move |notes| notes.add_owner(name, webhook)).await
}

#[tauri::command]
pub async fn edit_owner(
    current: String,
    name: String,
    webhook: WebhookEdit,
    app: AppHandle,
) -> Result<OwnerBook, String> {
    let current = OwnerName::parse(&current)?;
    let name = OwnerName::parse(&name)?;
    let webhook = webhook.parse()?;
    change_owners(&app, move |notes| notes.edit_owner(&current, name, webhook)).await
}

#[tauri::command]
pub async fn delete_owner(name: String, app: AppHandle) -> Result<OwnerBook, String> {
    let name = OwnerName::parse(&name)?;
    change_owners(&app, move |notes| notes.delete_owner(&name)).await
}

#[tauri::command]
pub async fn assign_owner(
    cidrs: Vec<String>,
    owner: Option<String>,
    app: AppHandle,
) -> Result<OwnerBook, String> {
    let subnets: Vec<Subnet> = inventory::parse_subnets(&cidrs)?.into_iter().collect();
    let owner = owner.as_deref().map(OwnerName::parse).transpose()?;
    change_owners(&app, move |notes| notes.assign(&subnets, owner.as_ref())).await
}

#[tauri::command]
pub async fn remove(cidrs: Vec<String>, app: AppHandle) -> Result<Vec<SubnetRow>, String> {
    let subnets: Vec<Subnet> = inventory::parse_subnets(&cidrs)?.into_iter().collect();
    off_main(&app, move |state| {
        state.update_inventory(|inventory| inventory.remove(&subnets))?;
        state.update_notes(|notes| {
            notes.forget(&subnets);
            Ok(())
        })?;
        state.rows()
    })
    .await
}

#[tauri::command]
pub async fn settings(state: State<'_, AppState>) -> Result<SettingsSheet, String> {
    state.settings().map(SettingsSheet::new)
}

#[tauri::command]
pub async fn save_settings(
    settings: serde_json::Value,
    app: AppHandle,
) -> Result<Settings, String> {
    let settings: Settings = serde_json::from_value(settings).map_err(|err| err.to_string())?;
    off_main(&app, move |state| state.replace_settings(settings)).await
}

#[tauri::command]
pub async fn check(
    cidrs: Option<Vec<String>>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RunSummary, String> {
    workflow::check(&state, cidrs, &|progress| emit_progress(&app, progress)).await
}

#[tauri::command]
pub async fn probe(
    cidrs: Option<Vec<String>>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RunSummary, String> {
    let hosts = state
        .inventory()?
        .scope(cidrs.clone())?
        .iter()
        .filter_map(|bucket| bucket.proxies.first().map(|proxy| proxy.host))
        .collect();
    locate_in_background(&app, hosts);
    workflow::probe(&state, cidrs, &|progress| emit_progress(&app, progress)).await
}

#[tauri::command]
pub async fn stop(state: State<'_, AppState>) -> Result<(), String> {
    state.slot.stop();
    Ok(())
}

#[tauri::command]
pub async fn export_formats() -> Vec<FormatSheet> {
    ExportFormat::sheets()
}

#[tauri::command]
pub async fn export(
    format: ExportFormat,
    path: PathBuf,
    cidrs: Option<Vec<String>>,
    app: AppHandle,
) -> Result<Exported, String> {
    off_main(&app, move |state| {
        let buckets = state.inventory()?.scope(cidrs)?;
        export::export(format, &path, &buckets, &*state.notes()?)
    })
    .await
}

async fn off_main<T, Work>(app: &AppHandle, work: Work) -> Result<T, String>
where
    T: Send + 'static,
    Work: FnOnce(&AppState) -> Result<T, String> + Send + 'static,
{
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || work(&app.state::<AppState>()))
        .await
        .map_err(|err| err.to_string())?
}

async fn change_owners(
    app: &AppHandle,
    change: impl FnOnce(&mut Notes) -> Result<(), String> + Send + 'static,
) -> Result<OwnerBook, String> {
    off_main(app, move |state| {
        state.update_notes(change)?;
        state.owner_book()
    })
    .await
}

fn locate_in_background(app: &AppHandle, hosts: Vec<Ipv4Addr>) {
    if hosts.is_empty() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let rows = match workflow::locate(&state, hosts).await {
            Ok(rows) => Ok(rows),
            Err(_) => state.rows(),
        };
        if let Ok(rows) = rows {
            let _ = app.emit(LOCATED_EVENT, rows);
        }
    });
}

fn emit_progress(app: &AppHandle, progress: RunProgress) {
    let _ = app.emit(PROGRESS_EVENT, progress);
}
