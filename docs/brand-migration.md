# Paste3000 rebrand and update compatibility

Paste3000 is the visible product name starting with the 0.4 series. The old PasteAtlas repository, Tauri productName and identifier, Rust binary name, startup task, custom data folder, backup extension and signed release channel are intentionally retained for now. Changing the NSIS product name changes the uninstall/install-location lookup; changing the repository path would violate the existing update validation. This avoids silent data/history loss and duplicate installs.

The main panel, settings, dialogs, window titles, tray tooltip and user-facing localized strings use the new identity. The OS installation display name may still be PasteAtlas until a separately tested migration. Do not change the installer identity without upgrading a real 0.3.2 installation and checking exactly one install entry, shortcuts, startup, history/settings/favourites, backup compatibility, and signed updater behavior. Retain the prior backup format and release repository.

The new icon will be added only after the requested image provider has returned a verified image; do not claim the old icon is redesigned.