# Privacy and local data

Clipboard history is enabled by default. GlassDrift keeps up to 20 copied text items in memory and respects Windows clipboard history exclusion flags. Turn off clipboard history in Dock Settings to clear the list and stop collection. Selecting a result in `clips:` replaces the Windows clipboard and pastes the text into the previous app.

In `clips:`, Ctrl+P pins or unpins a snippet. GlassDrift saves up to ten pinned snippets on disk with Windows DPAPI for your user account. Clearing clipboard history keeps these pins. Settings exports exclude both pinned snippets and the credentials file.

Windows reads text from selected screen areas, screenshots and image files locally. GlassDrift generates QR codes locally as well. The optional badge display reads unread counts for Store apps from the Windows notification database.

Lyrics are off by default. Enabling them in Now Playing sends the track title and artist to LRCLIB to look up timed lyrics.

The dock, launcher, previews and core system widgets work locally. GlassDrift does not send telemetry. Windows provides app discovery, search results, window thumbnails, media sessions, and audio levels. Live glass samples pixels in memory. Turn off **Sample dock glass** if you prefer a static dock background.

Quick settings asks Windows for nearby Wi-Fi networks, paired Bluetooth devices and the programs playing sound, only to show them. A Wi-Fi password you type there is handed to Windows, which saves it in its own network profile; GlassDrift does not keep it.

Optional widgets and wallpaper searches contact their providers directly. Location, search terms, account identifiers and credentials are sent when the corresponding integration needs them. Local AI usage widgets read the provider-specific local usage files. Remote integrations are opt-in through settings or adding a widget. See the provider's terms for its handling of requests.

Preferences, recent items, optional encrypted credentials and downloaded wallpapers are stored under `%LOCALAPPDATA%\GlassDrift OSS`. Secret values saved in the app use per-user Windows DPAPI. Uninstalling leaves this directory in place so reinstalling recovers your preferences. Delete the directory yourself to remove the profile.

Report a security issue privately using [GitHub vulnerability reporting](https://github.com/Rajsitaula/glassdrift-oss/security/advisories/new). Include reproduction conditions with credentials and user data removed.

The Stock Chart, Stock Watchlist and Crypto widgets ask Yahoo Finance for the prices of the symbols you chose (or a few well-known ones) while the widget is on the dock. Only the symbol is sent.
