use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use crate::inventory::Inventory;
use crate::inventory_file::InventoryFile;
use crate::notes::{Notes, NotesFile};
use crate::settings::{Settings, SettingsFile};
use crate::slot::RunSlot;
use crate::wire::{OwnerBook, OwnerView, SubnetRow};

const INVENTORY_FILE: &str = "proxies.json";
const NOTES_FILE: &str = "tags.json";
const SETTINGS_FILE: &str = "settings.json";
const UNAVAILABLE: &str = "App state is unavailable.";

pub struct AppState {
    inventory: Mutex<Inventory>,
    notes: Mutex<Notes>,
    settings: Mutex<Settings>,
    inventory_file: InventoryFile,
    notes_file: NotesFile,
    settings_file: SettingsFile,
    pub slot: RunSlot,
}

impl AppState {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let inventory_file = InventoryFile::new(dir.join(INVENTORY_FILE));
        let notes_file = NotesFile::new(dir.join(NOTES_FILE));
        let settings_file = SettingsFile::new(dir.join(SETTINGS_FILE));
        Ok(Self {
            inventory: Mutex::new(Inventory::restore(inventory_file.load()?)),
            notes: Mutex::new(notes_file.load()?),
            settings: Mutex::new(settings_file.load()?),
            inventory_file,
            notes_file,
            settings_file,
            slot: RunSlot::new(),
        })
    }

    pub fn inventory(&self) -> Result<MutexGuard<'_, Inventory>, String> {
        self.inventory.lock().map_err(|_| UNAVAILABLE.to_string())
    }

    pub fn rows(&self) -> Result<Vec<SubnetRow>, String> {
        let inventory = self.inventory()?;
        let notes = self.notes()?;
        Ok(SubnetRow::list(&inventory.buckets(), &notes))
    }

    pub fn owner_book(&self) -> Result<OwnerBook, String> {
        let inventory = self.inventory()?;
        let notes = self.notes()?;
        Ok(OwnerBook {
            owners: OwnerView::list(&notes),
            rows: SubnetRow::list(&inventory.buckets(), &notes),
        })
    }

    pub fn notes(&self) -> Result<MutexGuard<'_, Notes>, String> {
        self.notes.lock().map_err(|_| UNAVAILABLE.to_string())
    }

    pub fn update_notes<R>(
        &self,
        change: impl FnOnce(&mut Notes) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut notes = self.notes()?;
        let mut candidate = notes.clone();
        let result = change(&mut candidate)?;
        self.notes_file.save(&candidate)?;
        *notes = candidate;
        Ok(result)
    }

    pub fn settings(&self) -> Result<Settings, String> {
        self.settings
            .lock()
            .map(|settings| settings.clone())
            .map_err(|_| UNAVAILABLE.to_string())
    }

    pub fn replace_settings(&self, next: Settings) -> Result<Settings, String> {
        let mut settings = self.settings.lock().map_err(|_| UNAVAILABLE.to_string())?;
        self.settings_file.save(&next)?;
        *settings = next.clone();
        Ok(next)
    }

    pub fn update_inventory<R>(
        &self,
        change: impl FnOnce(&mut Inventory) -> R,
    ) -> Result<R, String> {
        let mut inventory = self.inventory()?;
        let mut candidate = inventory.clone();
        let result = change(&mut candidate);
        self.inventory_file.save(&candidate.buckets())?;
        *inventory = candidate;
        Ok(result)
    }

    pub fn persist_inventory(&self) -> Result<(), String> {
        let inventory = self.inventory()?;
        self.inventory_file.save(&inventory.buckets())
    }
}
