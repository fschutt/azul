# AzContacts' scenario pictures

One line per picture, in the order a file takes them. The gate keeps the pictures of a file in
`demo-out/wp-b/scenarios/AzContacts/<file>/` and the log of the run has the same caption in its `SHOT` line.
A file whose name holds `_phone_` runs with `AZCONTACTS_FORM=phone` (411 x 760 to start with); `contacts_device_*`
run on a phone itself (Android, iOS).

## contacts_desktop_first_look

AzContacts on a desktop (1280 x 800, flora) with the 300 sample contacts: the sidebar holds the address books (All contacts, Favorites, Possible duplicates, Recently added, each with its count) and the groups; the ribbon runs over the main view with Home open; the main view is the list (search, order, the name and count of what is shown, the contacts in letter sections, the A-Z bar) with the Preview docked at its right showing the first contact's card; no bar stands at the foot while there is no notice.

1. Desktop, light, flora: the sidebar with the address books and the groups, the ribbon on Home, the list of 300 contacts, the Preview with the first contact's card, no bar at the foot
2. The same window in dark
3. The flat theme

## contacts_desktop_the_four_tabs_and_the_name_band

The ribbon's four tabs, each a band as tall as the others: File is the LOCATION (Contacts over the name of what the list shows, with the ... for File's old items and no pen), Home holds the contact's commands, Share the copy, export and print commands, View the order and the layout toggles.

1. Home, the tab the window starts on: the band (the contact's first name small over its last name big, four buttons and the bar), then New contact, the contact's Edit / Favorite / Delete, Call and Mail, Import and Merge duplicates
2. File, the first tab, is the location: Contacts as the crumb, the name of what the list shows big and bold, the ... for File's old items
3. Share: Share (where the platform has a share sheet, as a scripted run does), Copy vCard, Export contact and Export list, Print contact and Print list
4. View: the order (first name, last name) and the Preview and Sidebar toggles
5. Back on Home

## contacts_desktop_sidebar_lists_and_groups

Choosing a row of the sidebar changes what the list shows: Favorites (12 in the sample), a group, Recently added (the six the sample dates in the last days) and All contacts again; the heading over the list names it and counts it.

1. Favorites: the twelve favorite contacts, the heading says so, the row of the sidebar is selected
2. The group Book club: its members, in letter sections
3. Recently added: the contacts added in the last 30 days
4. Possible duplicates: the merge screen replaces the list, the Preview gives way

## contacts_desktop_rail_and_quick_access

Collapsed by its toggle the sidebar is the 18 px rail: the smart lists as icons at the top, the quick-access buttons (Favorite, Call, Edit and, LAST, nearest the thumb, New contact) at the bottom, the badge of the possible duplicates and the toggle under them.

1. The rail: navigation icons at the top, four quick-access buttons anchored at the bottom (New contact last), the duplicates badge and the toggle
2. Favorite: the selected contact's star flipped, the button shows it
3. Edit: the form of the selected contact
4. New contact, the last quick-access button: the empty form
5. The toggle again: the sidebar is expanded

## contacts_desktop_preview_card_and_details

The Preview shows the CARD of the selected contact: the initials or the photo, the name, the line under it, each phone number and address with the button that calls or writes.

1. Robin Weber's card in the Preview: the name, the line under it, two phone numbers and an address with their call and mail buttons, the pen and the (?) buttons in the header
2. The first (?) opened its popover: the address
3. The pen: the contact's form
4. View > Preview off: the list has the whole width
5. View > Preview on again: the card is back

## contacts_desktop_follow_the_top_row

When the list is scrolled (the wheel) and its scroll settles, the selection - and so the Preview - moves to the contact at the TOP EDGE of the list; scrolled back to the top it is the first contact again.

1. At rest: the first contact of the list is selected, its card is in the Preview
2. The list scrolled down by a wheel: the contact at the top edge is the selected one and its card is in the Preview
3. Scrolled on: the Preview followed again
4. Scrolled back to the top: the first contact again
5. The arrow keys step from contact to contact: the selection holds where the key put it

## contacts_desktop_search_order_and_the_a_to_z_bar

The search field narrows the list while typing (krug finds Ben Krüger only; a click selects him); emptying it brings the 300 back; the order (first or last name) re-sorts the list and its letters; a letter of the A-Z bar scrolls to its section.

1. The search krug: Ben Krüger is the only contact, the heading counts one
2. A click on the row selects it: his card is in the Preview
3. Ordered by last name: the letters are the family names' letters
4. The letter K of the A-Z bar: the list scrolled to the section K

## contacts_desktop_new_contact_form

New contact opens the form in the main view (the Preview gives way): a bad e-mail address is refused with a message that names it; with a good one, and a birthday picked on the calendar (Year unknown), Save writes the contact: the list has 301 contacts and the new one is selected.

1. New contact: the form replaces the list, the Preview gives way
2. Save with a bad address: the form stays and says which address is no address
3. A birthday: the calendar opens on 1 January with Year unknown ticked
4. Saved: the new contact is in the list and selected, its card is in the Preview

## contacts_desktop_delete_asks_first

Delete does not delete: it asks at the top of the card (Delete in red, Keep).

1. Delete asked: the question stands at the top of the card, Delete in red and Keep
2. Deleted: the search finds nobody now, the status line says who went

## contacts_desktop_merge_duplicates

Merge duplicates opens the merge screen at the first of the three pairs of possible duplicates of the sample: the Left / Right pickers stand in one column; Merge writes one contact and removes the other (299 contacts, two pairs left); Not a duplicate dismisses a pair for good.

1. The merge screen: the first pair, a Left / Right choice per field, Merge and Not a duplicate
2. The next pair
3. Merged: one contact fewer, the status line names the one that stayed
4. Not a duplicate: the pair is dismissed for good

## contacts_desktop_a_notice_comes_after_copy_vcard

The footer exists only while there is something to say: with the 300 sample contacts and their possible duplicates no bar stands at the foot (the count is in the list's heading and the duplicates are the rail's badge); Copy vCard says whose card is on the clipboard and the bar stands with those words.

1. The window ends with the list: no bar stands at the foot while there is no notice
2. A notice speaks: the bar stands at the foot with the words of what was done

## contacts_desktop_import_a_vcard_file

A .vcf file arrives as a drop, File's Import and the system's open handler deliver it (the op does what they do): the import preview lists its three cards - two new, one possible duplicate of Anna Berg - and nothing is imported before Import is pressed; Import adds the two new ones into the group Imported (302 contacts).

1. The import preview of friends.vcf: three cards, two new and one possible duplicate of Anna Berg, the group the new ones go into
2. Imported: the group Imported holds the two new contacts, the status line says how many

## contacts_desktop_import_field_names_the_file

A .vcf file arrives: the file field of the import screen holds the file's name only, not the path of the folder it lies in (the file is still read from its path).

1. The import screen of a file that arrived: the file field names friends.vcf and shows no folder

## contacts_desktop_import_a_csv_file

A CSV file as Outlook writes it arrives: the preview maps its five columns by their headers (a picker each, the choice on one line, no sideways scroll), lists the two people, and Import adds them (302 contacts).

1. The CSV preview: five columns mapped by their headers, each picker on one line, the two people below
2. Imported: the two people from the file

## contacts_desktop_files_that_are_no_contacts_are_named

Every file that arrives is answered: a picture named picture.vcf opens the import preview with the kit's words (not a text file) and no rows; a text file that is no contacts file is named in the status line and changes nothing.

1. picture.vcf is a picture: the preview says it is not a text file and lists nobody
2. notes.txt is no contacts file: the status line names it, the preview stays
3. Cancel: back to the list, nothing was imported

## contacts_desktop_file_menu_and_settings

On the File tab the ... beside the location's name opens File's old items (Import contacts, Export list, Print list, Settings, Keyboard shortcuts, About, Close) as a menu under it; the settings page replaces the window (Mod+, opens it, Escape closes it).

1. The ... of the location pressed: File's old items are the system's menu on a desktop (a headless host draws none, so the picture shows the window under it)
2. The settings page (Mod+,) replaces the window
3. Escape: the window again

## contacts_desktop_settings_page_switches_the_mode

Mod+, opens the kit's settings page in the window (General: the appearance, the language); choosing Dark and OK leaves the page and the window is dark.

1. The settings page: the categories at the left, General's options (theme, mode, language)
2. Dark chosen and kept with OK: the window is dark

## contacts_desktop_share_tab_copy_export_and_print

The Share tab acts on the selected contact and on the list: Copy vCard puts the card on the clipboard and says so; Export contact and Export list write .vcf files under exports/ in the data folder (the status line says where); Print contact and Print list write PDFs there.

1. Copy vCard: the status line says whose card is on the clipboard
2. Export contact: the .vcf file under exports/, the status line has its path
3. Print contact: the card as a PDF under exports/
4. Print list: the list as a PDF under exports/

## contacts_desktop_keys

The keyboard: Down and Up step from contact to contact; Mod+N opens the new contact form, Mod+E the selected contact's form, Mod+I the import screen, Mod+D the merge screen; Escape leaves each and the list is back.

1. Mod+N: the new contact form
2. Mod+I: the import screen
3. Mod+D: the merge screen

## contacts_phone_rail_and_drawer

AzContacts with the phone's layout (AZCONTACTS_FORM=phone, 411 x 760): the tab row is the full width with icon squares, the 18 px rail stands below it beside the list with the quick-access buttons at its bottom, the Preview is the bottom pane.

1. Built for a phone: the list with all the room, the 18 px rail under the tab row, the tabs are icons, the Preview is the bottom pane
2. The drawer is open: the address books and the groups, the view pushed aside (not covered)
3. Favorites chosen: the drawer closed, the list shows the twelve
4. Dark

## contacts_phone_the_quadrant_band_the_tabs_and_the_chevron

On a phone the tab headers are icon squares and a band's buttons are icons (the words are their names for a screen reader and their tooltips).

1. Home on a phone: the band with the contact's first name small over its last name big, four icon buttons in a quadrant (New contact, Edit, Favorite, Delete) and the bar
2. Share: Share (where the platform has a share sheet, as a scripted run does), Copy vCard, Export, Print
3. View: the order, the Preview and the Sidebar
4. File: the location block with the ... on a phone
5. The chevron folded the band away: the list has the room of the band
6. The chevron again: the band is back

## contacts_phone_tapping_the_tab_pills

A tap on each of the four icon pills of the tab row shows its tab: File, Home, Share, View.

1. The first pill, File: the location
2. The second pill, Home
3. The third pill, Share
4. The fourth pill, View

## contacts_phone_the_preview_pane_follows_the_top_row

On a phone the Preview is the bottom pane (a grip, four detents): scrolling the list moves the selection - and the card in the pane - to the contact at the TOP EDGE of the list, as it does on a desktop; a tap on the grip changes how much of the pane shows.

1. At rest: the first contact is selected, its card is in the bottom pane
2. The list scrolled: the pane shows the contact at the top edge
3. Scrolled on: the pane followed again
4. A tap on the grip: the pane at the next detent, the selection stays
5. Back at the top: the first contact again

## contacts_phone_a_contacts_sheet_and_its_question

A contact's quick-action sheet (opened by the debug op that a long press stands in for): Call, Mail, Share (where the platform has a share sheet), Favorite, Edit and, last and in red, Delete.

1. A contact's quick-action sheet: Call, Mail, Share (where the platform has a share sheet, as a scripted run does), Favorite, Edit and, last and in red, Delete
2. Delete asks: the question in a sheet of its own, Delete in red and Keep
3. Edit from the sheet: the form of that contact, in one column
4. Deleted from the sheet: one contact fewer, the status line says who

## contacts_phone_a_long_press_on_a_row_opens_its_sheet

A long press on a contact's row in the list (about 300 px from the top of a 760 px window, where the first contact stands) selects it and opens its quick-action sheet.

1. A long press on the first contact: its sheet over the frame
2. Escape: the sheet is closed

## contacts_phone_small_window_and_the_file_sheet

The smallest phone, 360 x 640 (AZCONTACTS_FORM=phone): the frame keeps its places, the File tab shows the location with its ... and the ... opens File's old items as the phone's quick-action sheet; Settings opens the kit's page in the window and Escape comes back.

1. 360 x 640: the same frame, the list, the rail; the A-Z strip is short here and writes every third letter
2. File: the location block on a phone
3. The ... opened File's old items as the quick-action sheet
4. Settings from File's sheet: the kit's settings page in the same window
5. Escape closes the settings page: the frame again

## contacts_phone_the_edit_form_is_one_column

New contact from the rail's last quick-access button (nearest the thumb): the form is one column as wide as the view beside the rail; a name and a phone number, Save: the list has 301 contacts and the new one is selected.

1. New contact on a phone: the form in one column beside the rail
2. The form filled in
3. Saved: the contact is selected, its card in the pane

## contacts_phone_import_and_merge_screens

The screens that replace the list on a phone: the import preview of a vCard file (each person on a few lines, no table) and the merge screen (each field's two values side by side, the picker under them) are as wide as the view beside the rail; Mod+D opens the merge screen (a phone has no status line: the rail's badge and the sidebar's Possible duplicates lead there too).

1. The import preview on a phone: the check box and the name on one line, what is known under it
2. The merge screen on a phone: the two values side by side, the picker under them

## contacts_phone_three_phone_sizes

The phone's layout at three window sizes - the smallest phone (360 x 640), an iPhone with the island (393 x 852, the display preset iphone_island) and a Pixel 8 (411 x 914, pixel8): the 18 px rail, the tab row from the left edge, the list, the bottom pane and the status line keep their places.

1. 360 x 640
2. 393 x 852 on an iPhone with the island
3. 411 x 914 on a Pixel 8 with the camera hole

## contacts_phone_text_sizes

The phone's layout (AZCONTACTS_FORM=phone, 411 x 760) at the engine's system text sizes 1.0, 1.3 and 2.0 (the op set_system_accessibility): the frame keeps its places, the rail stays 18 px, the text and the rows grow; the drawer and a contact's sheet at 2.0.

1. Phone layout at the system text size 1.0: the list, the rail, the pane, the status line
2. Phone layout at the system text size 1.3
3. Phone layout at the system text size 2.0: rows, the search field and the pane grow with the text
4. The drawer at text size 2.0
5. A contact's sheet at text size 2.0: every row on its own line

## contacts_device_first_look

On a phone itself (the window is the phone's): the first start is an empty address book (the list says there are no contacts yet and offers New contact); the sample op fills it; the first contact's card is in the bottom pane; the drawer lists the address books; a list is chosen and the drawer closes.

1. First start, no data: the empty state with its New contact button, the rail
2. The sample address book read: the list, the first contact's card in the bottom pane
3. The drawer
4. Favorites chosen: the drawer closed, the twelve favorites

## contacts_device_text_size

AzContacts on a phone under the SYSTEM text size, which the run sets before it starts the app (iOS Simulator: `xcrun simctl ui <udid> content_size <category>`; Android: `adb shell settings put system font_scale <1.0 | 1.3 | 2.0>`; a desktop run sets it with the op `set_system_accessibility`).

1. The list, the rail and the pane at this text size
2. The drawer at this text size
3. A contact's sheet at this text size

## contacts_phone_the_a_to_z_strip
0. The A-Z strip on a phone: a finger wide (48 dp), the letters narrow and dimmed where no contact starts with them
1. A finger down on the strip: the letter under it is lit, a bubble beside the strip names it, the list shows that letter's section
2. Dragged down the strip: the bubble follows the finger, the list follows the letter
3. The finger lifted: the bubble is gone, the list stays at the letter

## contacts_desktop_open_with

The system plays "Open with" (the engine's simulate_open of friends.vcf and notes.txt): the vCard opens as the import preview - three cards, two new and one possible duplicate of Anna Berg - nothing is imported before Import is pressed, and the status line names notes.txt as no contacts file.

1. Open with: the system hands the app friends.vcf and notes.txt - the vCard is the import preview (three cards, two new, one possible duplicate), the status line names the text file as no contacts file

## contacts_phone_share_hands_the_card_to_the_system

A contact's sheet has a Share row where the platform has a share sheet (a scripted run has one that records what it is given): the row writes the card as "Amelie Becker.vcf" into the exports folder and hands that one file to the system's sheet, titled with the contact's name; the sheet closes.

1. The sheet of a contact: Call, Mail, Share, Favorite, Edit and, last and in red, Delete - Share is there because the platform has a share sheet
2. Share: the card went to the system's sheet as one .vcf file titled with the contact's name, the sheet is closed

## contacts_phone_the_band_has_the_first_name_over_the_last

On a phone the Home band names the selected contact in two lines: the first name small, the last name big under it. There is no line of the shown list over them.

0. The band on a phone: the first name small over the last name big, the quadrant of four buttons and the bar

## contacts_desktop_accounts_add_account

Settings > Accounts on a desktop: the way to the contacts of a server. Nothing here asks a server.

1. Add account: an address that is none, and what to enter
2. Google takes no password for contacts and calendars: the page says so and asks no server
