# AzTasks scenario pictures: one caption per `take_screenshot`, in the order of the steps

Each file in this folder is ONE test; every `take_screenshot` step is preceded by a `print` step whose text starts with `SHOT` (the gate's `scripts/ci/wp_b_gate.sh` copies those lines to `<name>.captions.txt`, the pictures are `shot-000.png`, `shot-001.png`, ... in the same order). The file name says where the file runs: `tasks_desktop_*` on a desktop, `tasks_phone_*` with the phone's layout in a desktop window (`AZTASKS_FORM=phone`, started at 411 x 760), `tasks_device_*` on an Android or iOS device.

## tasks_desktop_board_and_month
0. Work as its board: To do, Doing, Done
1. Scheduled as the planned month: every task on its due day
2. Today chosen again: the plain list (a board and a month are layouts of one list / of Scheduled)

## tasks_desktop_file_location
0. File tab: the location of the window, the crumb over the name of the shown list, the File pages under it
1. The `...` pressed: File's old items are the system's menu on a desktop (a headless host draws none, so the picture shows the window under it)

## tasks_desktop_first_look
0. Desktop, light, flora: the sidebar with the smart lists and the lists (counts), the tasks of Today with their check boxes, the Preview with the first task, no line at the foot
1. The same window in dark
2. The flat theme

## tasks_desktop_follow_top_row
0. All: the first task of the first list is selected and shown in the Preview
1. The list scrolled: the selected row and the Preview are the task now at the top edge
2. A key moved the selection by one row: it holds until the list is scrolled on
3. Scrolled back to the top: the first task again

## tasks_desktop_preview_details
0. The Preview: the task, and five (?) buttons for what is about it
1. The first (?), the schedule: due day and time, repeat, reminder
2. The popover closed with Escape: the pane is as it was

## tasks_desktop_quick_add_keyboard
0. A task typed in plain words: the chips show the due day and time, the tag and the priority it was read as
1. Enter added it: the new task is selected and in the Preview
2. With the list focused the arrow keys step the selection

## tasks_desktop_rail_quick_access
0. The rail: navigation icons at the top, the quick-access buttons at the bottom (New task last, nearest the thumb), the pies and the toggle
1. The sidebar open again

## tasks_desktop_ribbon_views_sorting_repeat
0. Home: New, Manage, Due, Repeat (the rule of the selected task, a drop-down), Arrange
1. View: the layout (List, Board, Month), the sorting, what to show, the appearance
2. Sorted by due date (shown in a list)

## tasks_desktop_sidebar_lists
0. Upcoming chosen: the tasks of the next seven days by day, the row lit
1. File chosen: the name of the list in the location band, the File pages under it
2. Flagged chosen
3. A list chosen (Household): its open tasks, then its completed ones folded; the name over the crumb Tasks
4. Completed chosen: the completed tasks by the day they were done

## tasks_desktop_text_sizes
0. Text size 1.0
1. Text size 1.3
2. Text size 2.0

## tasks_device_first_look
0. First start, no data: the empty state of the list, the quick-add line, the rail
1. The sample lists and tasks read: Today, the Preview's pane with the first task
2. The drawer
3. A list chosen

## tasks_device_text_size
0. The rail and the list at this text size
1. The drawer at this text size

## tasks_phone_move_to_a_list
0. The task's sheet has the Move to row between the dues and Delete
1. Move to chosen: the sheet of the lists, the task's title over Move to...
2. Groceries chosen: the sheet closed, the task is in that list now

## tasks_phone_preview_pane
0. The bottom pane at its peek: the task at the top of the list, the (?) buttons in its header
1. A tap on the grip: the pane at half height
2. The schedule (?) on a phone: the popover lies inline over the window

## tasks_phone_rail_and_drawer
0. Built for a phone: the list with all the room, the 18 px rail under the tab row, the tabs are icons, the Preview a bottom pane
1. The drawer is open: the smart lists and the lists, the list pushed aside (not covered)
2. A list chosen: the drawer closed, the list in the main view
3. Dark

## tasks_phone_small_and_file_sheet
0. A 360 x 640 phone: the rail, the list, the Preview's pane
1. File's `...` on a phone: the old items as the quick-action sheet
2. The File pages inside the frame: the strip and the tab pills stay, every page in one scroll under its name

## tasks_phone_task_sheet
0. A long press on a task: its quick-action sheet over the frame, the destructive row last and in red
1. Flag chosen: the sheet closed, the flag on the task's row

## tasks_phone_text_sizes
0. Text size 1.0
1. Text size 1.3
2. Text size 2.0
3. The drawer at text size 2.0

## tasks_phone_month
0. The planned month on a phone: the bar with the month, the weekdays, a day's number over a dot per task, today on the accent, and under the grid today's tasks as rows
1. A busy day tapped: the day is picked (its box on the selection) and its tasks stand under the grid
2. Previous month: the grid of the month before, the day list names its first day (or today where the month has it)

## tasks_phone_board
0. The board on a phone: the switch of the three columns, To do chosen, its title and count, a card per task
1. Doing chosen: nothing is started, the column says to press and hold a task and choose Start
2. Done chosen: the completed cards of the list

## tasks_phone_board_sheet
0. A long press on a card: the task's sheet with Complete, Start, Flag, the dues, Move to and Delete (red, last)
1. Start chosen, Doing shown: the card moved to the Doing column

## tasks_device_month_and_board
0. The planned month on the phone itself: the day grid with its dots, today on the accent, today's tasks under it
1. A busy day tapped with a finger's tap: its tasks under the grid
2. The board on the phone itself: the switch of the three columns, one column with its count and cards
3. Doing chosen

## tasks_desktop_export_names_the_file_and_goes_to_the_share_sheet
0. The bar with /export lists Export as iCalendar, the one command that starts with it
1. Exported: the notice says how many to-dos and the name of the file, and the file went to the system's share sheet

## tasks_phone_the_band_has_the_title_alone

On a phone the Home band has the name of the shown list (or the title of the selected task) as its one big line and no small line over it.

0. The band on a phone: the title alone, the quadrant of four buttons and the bar

## tasks_desktop_no_line_at_the_foot_while_all_is_saved

No window has a standing status line: while every write is saved the window ends with its main view and has no footer. The footer shows only while a write is failing.

0. The window with no line at the foot

## tasks_desktop_empty_start

An empty folder: what is typed at once goes into the line for a new task. It runs without the sample.

0. The first start: the caret is in the line for a new task
1. Typed at once and Return: the first task
