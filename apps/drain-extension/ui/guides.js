// The official exports: where they are and how to ask for them. These need no access to any site: the page only opens the address.
const DRAIN_GUIDES = [
  { id: "takeout", name: "Google Takeout", url: "https://takeout.google.com/", app: "AzNotes, AzTasks, AzContacts, AzCalendar, AzPhoto, AzDrive", steps: {
    en: ["Choose the products and press Next step.", "Choose .zip and 50 GB, then Create export.", "Download every part from the email into one folder."],
    de: ["Wählen Sie die Produkte und dann „Nächster Schritt“.", "Wählen Sie .zip und 50 GB, dann „Export erstellen“.", "Laden Sie alle Teile aus der E-Mail in einen Ordner."] } },
  { id: "apple", name: "Apple", url: "https://privacy.apple.com/", app: "AzNotes, AzContacts, AzCalendar, AzTasks", steps: {
    en: ["Sign in and choose Request a copy of your data.", "Tick notes, contacts, calendars and reminders, then complete the request.", "Download the files when Apple's email arrives, up to 7 days later."],
    de: ["Melden Sie sich an und fordern Sie eine Kopie Ihrer Daten an.", "Haken Sie Notizen, Kontakte, Kalender und Erinnerungen an und schließen Sie die Anfrage ab.", "Laden Sie die Dateien, wenn Apples E-Mail kommt, bis zu 7 Tage später."] } },
  { id: "notion", name: "Notion", url: "https://www.notion.so/", app: "AzNotes", steps: {
    en: ["Open the settings and find Export all workspace content.", "Choose Markdown & CSV and include subpages.", "Download the .zip from the email."],
    de: ["Öffnen Sie die Einstellungen und dort den Export aller Inhalte des Workspace.", "Wählen Sie „Markdown & CSV“ und schließen Sie Unterseiten ein.", "Laden Sie die .zip-Datei aus der E-Mail."] } },
  { id: "trello", name: "Trello", url: "https://trello.com/", app: "AzTasks", steps: {
    en: ["Open a board and its menu.", "Choose Print, export and share, then Export as JSON.", "Save the page as a .json file."],
    de: ["Öffnen Sie ein Board und sein Menü.", "Wählen Sie „Drucken, exportieren und teilen“, dann „Als JSON exportieren“.", "Speichern Sie die Seite als .json-Datei."] } },
  { id: "todoist", name: "Todoist", url: "https://app.todoist.com/app/settings/backups", app: "AzTasks", steps: {
    en: ["Open Settings, Backups.", "Download the newest backup."],
    de: ["Öffnen Sie Einstellungen, Backups.", "Laden Sie das neueste Backup."] } },
  { id: "whatsapp", name: "WhatsApp", app: "AzNotes, AzDrive", steps: {
    en: ["On the phone, open the chat and its menu.", "Choose Export chat, with or without media.", "Send the file to this computer."],
    de: ["Öffnen Sie am Telefon den Chat und sein Menü.", "Wählen Sie „Chat exportieren“, mit oder ohne Medien.", "Schicken Sie die Datei an diesen Computer."] } },
  { id: "telegram", name: "Telegram", app: "AzNotes, AzContacts, AzDrive", steps: {
    en: ["In Telegram Desktop, open Settings, Advanced, Export Telegram data.", "Choose the machine-readable JSON format."],
    de: ["Öffnen Sie in Telegram Desktop Einstellungen, Erweitert, Telegram-Daten exportieren.", "Wählen Sie das maschinenlesbare JSON-Format."] } },
];
if (typeof module !== "undefined") module.exports = { DRAIN_GUIDES };
