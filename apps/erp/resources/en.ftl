# AzERP's words in English (src/l10n.rs). Every key the source names is here and in de.ftl; the
# views' labels are the last section.

## The window

azerp-about-summary = Asset management for fixed assets, depreciation, categories, locations, maintenance logs, check-out/in, CSV import/export, and reports.
azerp-close-question = Save the open form?
azerp-close-text = Your changes are lost if you don't save them.
azerp-close-discard = Don't Save
azerp-save = Save
azerp-back = Back
azerp-next = Next
azerp-none = None
azerp-status-assets =
    { $count ->
        [one] 1 asset
       *[other] { $count } assets
    }
azerp-status-book-value = Book value { $value }
azerp-status-saving =
    { $count ->
        [one] Saving 1 file...
       *[other] Saving { $count } files...
    }
azerp-reading-register = Reading the asset register...
azerp-reading-register-detail = Loading asset files from storage...
azerp-nothing-here = No records found
azerp-no-screen = This page has no view yet.
azerp-panel-not-built = This panel is not built yet.
azerp-not-built = "{ $name }" is not built yet.
azerp-tab-table-missing = The table of this tab is missing.
azerp-table-no-records = This table reads no records.
azerp-nothing-recorded-asset = No entries recorded for this asset yet.
azerp-add-first = Add the first one with the button below.
azerp-nothing-recorded = No entries recorded yet.
azerp-none-yet = { $title }: none yet
azerp-date-placeholder = YYYY-MM-DD
azerp-type-to-find = Type to find: { $what }
azerp-choice-none = (none)
azerp-delete-ask = Delete { $number }?
azerp-delete-what = { $number } { $name }, with its maintenance and check-out records.
azerp-delete-detail = Permanently deletes the asset files. This cannot be undone.
azerp-delete = Delete

## The window's frame (the widget family: sidebar, ribbon, Preview, empty states)

azerp-modules = Modules
azerp-module-assets = Assets
azerp-help = Help
azerp-quick-import = Import CSV
azerp-quick-export = Export CSV
azerp-quick-new = New
azerp-sync = Sync
azerp-sync-saved = All saved
azerp-sync-saved-detail = Changes save locally as files.
azerp-sync-saving = Saving...
azerp-overdue = Overdue
azerp-overdue-detail =
    { $checkouts ->
        [0] No check-outs
        [one] 1 check-out
       *[other] { $checkouts } check-outs
    } and { $services ->
        [0] no services
        [one] 1 service
       *[other] { $services } services
    } past their day.
azerp-tab-file = File
azerp-tab-home = Home
azerp-tab-reports = Reports
azerp-tab-view = View
azerp-group-list = List
azerp-group-form = Form
azerp-group-record = Record
azerp-group-report = Report
azerp-group-depreciation = Depreciation
azerp-group-panes = Panes
azerp-open = Open
azerp-select-first = Select a record
azerp-select-first-why = Select a record in the table first.
azerp-select-asset-why = Select an asset in the register first.
azerp-cmd-open-reports = Reports
azerp-cmd-export-register = Export CSV
azerp-cmd-run = Depreciation run
azerp-cmd-export-schedule = Export schedule
azerp-cmd-preview = Preview
azerp-cmd-navigation-pane = Navigation
azerp-preview = Preview
azerp-preview-nothing = No record selected
azerp-preview-nothing-detail = Select a row of the table to see the record here.
azerp-preview-properties = Properties
azerp-schedule-line = { $year }: { $depreciation } written off, { $closing } left
azerp-more-lines = ... and { $count } more
azerp-banner-checkout-overdue =
    { $days ->
        [one] Overdue: { $custodian }, 1 day
       *[other] Overdue: { $custodian }, { $days } days
    }
azerp-banner-checkout-overdue-detail =
    { $days ->
        [one] Checked out to { $custodian }, due on { $due }: 1 day late.
       *[other] Checked out to { $custodian }, due on { $due }: { $days } days late.
    }
azerp-banner-service-overdue = Service overdue since { $when }
azerp-banner-service-due = Service due on { $when }
azerp-banner-service-detail = This asset is serviced every { $every } months; the next service is { $when }.
azerp-no-screen-detail = View { $view } is a { $kind } view. AzERP lists the rows of its tables and draws the asset screens. This one is not built yet.
azerp-load-sample = Load sample data
azerp-empty-first = Add the first record, import a CSV file, or load sample data to look around.

## The records' words

azerp-method-straight-line = Straight-line
azerp-method-declining-balance = Declining balance
azerp-status-in-use = In use
azerp-status-in-storage = In storage
azerp-status-checked-out = Checked out
azerp-status-in-repair = In repair
azerp-status-disposed = Disposed
azerp-maintenance-service = Service
azerp-maintenance-inspection = Inspection
azerp-maintenance-repair = Repair
azerp-maintenance-calibration = Calibration
azerp-maintenance-other = Other

## The overview and the schedule

azerp-book-value-today = Book value today
azerp-status = Status
azerp-custodian = Custodian
azerp-next-service = Next service
azerp-gain-on-disposal = Gain on disposal
azerp-loss-on-disposal = Loss on disposal
azerp-col-year = Year
azerp-col-months = Months
azerp-col-opening = Opening value
azerp-col-depreciation = Depreciation
azerp-col-accumulated = Accumulated
azerp-col-closing = Closing value
azerp-nothing-to-depreciate = No assets to depreciate.
azerp-nothing-to-depreciate-detail = All assets have already reached their residual value or were disposed of beforehand.
azerp-schedule = Depreciation schedule
azerp-chart-year-end-value = Book value at the end of each year
azerp-book-value = Book value

## The reports

azerp-assets-on-books = Assets on the books
azerp-cost = Cost
azerp-depreciation-year = Depreciation { $year }
azerp-checked-out = Checked out
azerp-disposed = Disposed of
azerp-chart-by-category = Book value by category
azerp-chart-by-year = Depreciation by year
azerp-services-due = Services due in the next { $days } days
azerp-service-due = { $number } { $name } - { $when }
azerp-service-overdue = { $number } { $name } - { $when } (overdue)
azerp-overdue-checkouts = Overdue check-outs
azerp-checkout-overdue =
    { $days ->
        [one] { $number } { $name } - { $custodian } - due { $due }, 1 day late
       *[other] { $number } { $name } - { $custodian } - due { $due }, { $days } days late
    }

## The depreciation run

azerp-step = Step { $step } of { $steps }: { $title }
azerp-nothing-depreciated = No assets were depreciated in { $year }.
azerp-total-year = Total { $year }
azerp-run-and-post = Run and post

## The import

azerp-choose-csv = Choose a CSV file...
azerp-import-help = A CSV file from a spreadsheet or another asset register: a header row naming the columns, one asset per row (comma, semicolon or tab). A row whose asset number is in the register updates that asset.
azerp-import-summary = { $file }: { $rows } rows — { $new } new, { $changed } changed, { $left } skipped
azerp-rows-left-out = Skipped rows
azerp-import-assets =
    { $count ->
        [one] Import 1 asset
       *[other] Import { $count } assets
    }
azerp-import-dialog = Import assets from CSV
azerp-cannot-read = { $path } cannot be read.
azerp-import-field-skip = (skip)
azerp-import-field-number = Asset number
azerp-import-field-name = Name
azerp-import-field-category = Category
azerp-import-field-location = Location
azerp-import-field-serial = Serial number
azerp-import-field-acquired = Acquisition date
azerp-import-field-cost = Acquisition cost
azerp-import-field-residual = Residual value
azerp-import-field-life = Useful life (years)
azerp-import-field-method = Depreciation method
azerp-import-field-rate = Declining rate (%)
azerp-import-field-status = Status
azerp-import-field-custodian = Custodian
azerp-import-field-maintenance-months = Maintenance interval (months)
azerp-import-field-disposed = Disposal date
azerp-import-field-disposal-amount = Disposal amount
azerp-import-field-book-value = Book value
azerp-import-field-notes = Notes
azerp-import-number-twice = Row { $row }: duplicate asset number { $number }; row skipped.
azerp-import-row = Row { $row }: { $problems }
azerp-import-acquired-not-a-day = invalid acquisition date “{ $text }”
azerp-import-no-acquisition-date = there is no acquisition date
azerp-import-no-acquisition-cost = there is no acquisition cost
azerp-import-life-not-years = useful life “{ $text }” must be a number of years
azerp-import-no-useful-life = there is no useful life
azerp-import-unknown-method = unrecognized depreciation method “{ $text }”
azerp-import-rate-not-percent = declining rate “{ $text }” must be a percentage
azerp-import-unknown-status = unrecognized status “{ $text }”
azerp-import-interval-not-months = maintenance interval “{ $text }” must be a number of months
azerp-import-disposal-not-a-day = invalid disposal date “{ $text }”

## Problems

azerp-problem-asset-needs-name = The asset needs a name.
azerp-problem-asset-needs-number = The asset needs an asset number.
azerp-problem-cost-negative = The cost cannot be negative.
azerp-problem-residual-range = The residual value must be between 0 and the cost.
azerp-problem-life-at-most = The useful life is at most { $years } years.
azerp-problem-rate-at-most = The declining-balance rate is at most 100 %.
azerp-problem-disposal-negative = The disposal amount cannot be negative.
azerp-problem-disposal-before-acquisition = The disposal date is before the acquisition date.
azerp-problem-not-an-amount = “{ $text }” is not a valid amount: { $why }
azerp-amount-two-minus-signs = two minus signs
azerp-amount-no-digits = no digits
azerp-amount-only-digits = only digits, one decimal separator and thousands separators
azerp-amount-two-decimal-separators = two decimal separators
azerp-amount-more-than-two-decimals = more than two decimals
azerp-amount-not-grouped-by-three = the thousands are not grouped by three
azerp-amount-too-large = too large
azerp-problem-not-a-day = “{ $text }” is not a valid date
azerp-problem-not-a-whole-number = “{ $text }” must be a whole number
azerp-problem-not-a-method = “{ $text }” is not a valid depreciation method
azerp-problem-not-a-rate = “{ $text }” is not a valid rate
azerp-problem-not-a-status = “{ $text }” is not a valid status
azerp-problem-not-a-maintenance-kind = “{ $text }” is not a valid maintenance type
azerp-problem-required = { $label } is required.
azerp-problem-at-least = { $label } must be at least { $min }.
azerp-problem-at-most = { $label } must be at most { $max }.
azerp-problem-whole-number = { $label } must be a whole number.
azerp-problem-field-amount = { $label }: { $why }
azerp-problem-field-day = { $label } must be a day (YYYY-MM-DD).
azerp-problem-field-choice = { $label } must be one of the choices.

## Notices

azerp-no-page = No page found at { $path }.
azerp-form-not-savable = This form cannot be saved yet.
azerp-record-gone = The record is not there any more.
azerp-asset-gone = The asset is not there any more.
azerp-saved = Saved
azerp-number-taken = { $number } is the number of { $name } already.
azerp-saved-asset = Saved { $number } { $name }
azerp-maintenance-logged = Logged maintenance of { $number }.
azerp-checked-out-already = { $number } is checked out already; check it in first.
azerp-disposed-no-checkout = A disposed asset cannot be checked out.
azerp-checked-out-to = { $number } is checked out to { $custodian }.
azerp-disposed-of = { $number } is disposed of.
azerp-not-checked-out = The asset is not checked out.
azerp-checked-in = { $number } is checked in.
azerp-deleted = Deleted { $number }
azerp-exported-register = Exported the register to { $key }.
azerp-exported-schedule = Exported the schedule to { $key }.
azerp-run-posted = Posted the depreciation run of { $year } ({ $total }) to { $key }.
azerp-files-unreadable =
    { $count ->
        [one] 1 file could not be read.
       *[other] { $count } files could not be read.
    }
azerp-sample-in = The sample register is loaded: { $count } assets.
azerp-imported = Imported { $new } new and { $changed } changed assets from { $file }.
azerp-imported-left-out = Imported { $new } new and { $changed } changed assets from { $file }; { $left } rows skipped.
azerp-not-saved = { $key } could not be saved: { $why }
azerp-file-missing = { $key } does not exist.
azerp-status-local-only = Other data stays on this device until sync is switched on.
azerp-db-not-saved = The database did not take it: { $why }
azerp-records-unreadable =
    { $count ->
        [one] 1 record of the database could not be read.
       *[other] { $count } records of the database could not be read.
    }
azerp-assets-from-files = The database could not be read, so the assets come from the record files for now: { $why }
azerp-migrated = The old record files are in the database: { $assets } assets, { $categories } categories, { $locations } locations, { $maintenance } maintenance entries, { $checkouts } check-outs.
azerp-migrated-skipped = The old record files are in the database: { $assets } assets, { $categories } categories, { $locations } locations, { $maintenance } maintenance entries, { $checkouts } check-outs. Files left out: { $skipped }.

## Shortcuts

azerp-shortcuts-register = Register
azerp-shortcuts-form = Form
azerp-shortcut-move = Move through the assets
azerp-shortcut-open = Open the asset
azerp-shortcut-sort = Sort by a column, add a second key
azerp-shortcut-filter = Filter the cursor's column
azerp-shortcut-close-form = Close the form without saving
azerp-shortcut-copy = Copy the selected rows

## Set-up and sign-in

azerp-setup-title = Set up AzERP
azerp-setup-intro = Create the company and its first administrator.
azerp-setup-company = Company name
azerp-setup-language = Language
azerp-setup-language-en = English
azerp-setup-language-de = German
azerp-setup-name = Name
azerp-setup-email = Email address
azerp-setup-password = Password
azerp-setup-password-again = Password again
azerp-setup-submit = Create administrator
azerp-setup-busy = Setting up...
azerp-setup-problem-empty = Fill in every field.
azerp-setup-problem-email = That is not an email address.
azerp-setup-problem-short = The password needs at least { $min } characters.
azerp-setup-problem-long = The password may have at most { $max } characters.
azerp-setup-problem-same = The two passwords are not the same.
azerp-setup-problem-done = AzERP is already set up. Sign in instead.
azerp-setup-problem-failed = The set-up did not work. Nothing was saved.
azerp-login-title = Sign in
azerp-login-email = Email address
azerp-login-password = Password
azerp-login-submit = Sign in
azerp-login-busy = Checking the password...
azerp-login-wrong = The email address or the password is not right.
azerp-login-locked = Too many tries. Wait { $seconds } seconds.
azerp-login-failed = The sign-in did not work. Try again.
azerp-login-idle = AzERP was locked after { $minutes } minutes without use.
azerp-sign-out = Sign out
azerp-sidebar-filter = Filter pages
azerp-sidebar-filter-none = No page matches
azerp-db-opening = Opening the books...
azerp-db-opening-detail = The database of this device is being opened.
azerp-db-unavailable = The database could not be opened.
azerp-db-retry = Try again
azerp-db-closed = The database is not open.
azerp-list-loading = Reading the rows...
azerp-list-failed = The rows could not be read.
azerp-list-empty = Nothing has been entered here yet.
azerp-list-no-source = This list has no table to read from yet.
azerp-list-capped = Showing { $shown } of { $total } rows.

## The views' labels (views/en.json, by the ERP's keys)

azerp-label-actions-add-asset = New asset
azerp-label-actions-add-category = New category
azerp-label-actions-add-location = New location
azerp-label-actions-cancel = Cancel
azerp-label-actions-check-in = Check in
azerp-label-actions-check-out = Check out
azerp-label-actions-delete = Delete
azerp-label-actions-depreciation-run = Depreciation run
azerp-label-actions-dispose = Dispose
azerp-label-actions-edit = Edit
azerp-label-actions-export-csv = Export CSV
azerp-label-actions-export-schedule = Export schedule
azerp-label-actions-import-csv = Import CSV
azerp-label-actions-log-maintenance = Log maintenance
azerp-label-actions-run-and-post = Run and post
azerp-label-actions-save = Save
azerp-label-actions-view = Open
azerp-label-actions-view-asset = Open asset
azerp-label-depreciation-declining-balance = Declining balance
azerp-label-depreciation-straight-line = Straight-line
azerp-label-fields-acquisition-cost-label = Cost
azerp-label-fields-acquisition-date-label = Acquired
azerp-label-fields-address-label = Address
azerp-label-fields-as-of-label = As of
azerp-label-fields-asset-count-label = Assets
azerp-label-fields-asset-name-label = Name
azerp-label-fields-asset-number-label = Asset no.
azerp-label-fields-book-value-label = Book value
azerp-label-fields-category-label = Category
azerp-label-fields-category-name-label = Category
azerp-label-fields-checked-in-label = Checked in
azerp-label-fields-checked-out-label = Checked out
azerp-label-fields-custodian-label = Custodian
azerp-label-fields-declining-rate-percent-label = Declining rate (%)
azerp-label-fields-depreciation-method-label = Depreciation method
azerp-label-fields-description-label = Description
azerp-label-fields-disposal-amount-label = Disposal amount
azerp-label-fields-disposal-date-label = Disposal date
azerp-label-fields-due-date-label = Due
azerp-label-fields-location-label = Location
azerp-label-fields-location-name-label = Location
azerp-label-fields-maintenance-cost-label = Cost
azerp-label-fields-maintenance-date-label = Date
azerp-label-fields-maintenance-interval-months-label = Service every (months)
azerp-label-fields-maintenance-kind-label = Kind
azerp-label-fields-note-label = Note
azerp-label-fields-notes-label = Notes
azerp-label-fields-performed-by-label = Performed by
azerp-label-fields-residual-value-label = Residual value
azerp-label-fields-run-date-label = Run date
azerp-label-fields-run-year-label = Year
azerp-label-fields-serial-number-label = Serial number
azerp-label-fields-status-label = Status
azerp-label-fields-useful-life-years-label = Useful life (years)
azerp-label-maintenance-calibration = Calibration
azerp-label-maintenance-inspection = Inspection
azerp-label-maintenance-other = Other
azerp-label-maintenance-repair = Repair
azerp-label-maintenance-service = Service
azerp-label-menu-asset-categories = Categories
azerp-label-menu-asset-locations = Locations
azerp-label-menu-asset-reports = Reports
azerp-label-menu-checkouts = Check-outs
azerp-label-menu-fixed-assets = Register
azerp-label-menu-maintenance = Maintenance
azerp-label-steps-parameters = Parameters
azerp-label-steps-preview = Preview
azerp-label-tab-checkouts = Check-outs
azerp-label-tab-depreciation-schedule = Depreciation schedule
azerp-label-tab-maintenance = Maintenance
azerp-label-tab-overview = Overview
azerp-label-view-asset-categories-title = Asset categories
azerp-label-view-asset-edit-title = Edit asset
azerp-label-view-asset-import-title = Import assets from CSV
azerp-label-view-asset-locations-title = Locations
azerp-label-view-asset-new-title = New asset
azerp-label-view-asset-reports-title = Asset reports
azerp-label-view-category-edit-title = Edit category
azerp-label-view-category-new-title = New category
azerp-label-view-checkout-new-title = Check out
azerp-label-view-checkouts-title = Check-outs
azerp-label-view-depreciation-run-new-title = Depreciation run
azerp-label-view-dispose-title = Dispose of the asset
azerp-label-view-fixed-assets-title = Fixed assets
azerp-label-view-location-edit-title = Edit location
azerp-label-view-location-new-title = New location
azerp-label-view-maintenance-title = Maintenance log
azerp-label-view-maintenance-new-title = Log maintenance

## Sidebar (generated by scripts/azerp_views_normalise.py: edit the PAGES table there)

azerp-group-dashboard = Dashboard
azerp-group-assets = Assets
azerp-group-accounting = Accounting
azerp-group-sales = Sales
azerp-group-purchasing = Purchasing
azerp-group-inventory = Inventory
azerp-group-banking = Banking
azerp-group-manufacturing = Manufacturing
azerp-group-logistics = Logistics
azerp-group-projects = Projects
azerp-group-hr = Human resources
azerp-group-support = Support
azerp-group-communication = Communication
azerp-group-import = Data import
azerp-group-administration = Administration
azerp-group-settings = Settings

azerp-label-menu-dashboard-main = Dashboard
azerp-label-menu-accounting-coa-list = Chart of accounts
azerp-label-menu-accounting-journal-entry-list = Journal entries
azerp-label-menu-receivables-payment-received-list = Payments received
azerp-label-menu-receivables-dunning-run-list = Dunning runs
azerp-label-menu-receivables-report-ar-aging = Receivables aging
azerp-label-menu-ap-supplier-invoice-list = Supplier invoices
azerp-label-menu-ap-payment-run-list = Payment runs
azerp-label-menu-accounting-budget-list = Budgets
azerp-label-menu-accounting-report-budget-vs-actuals = Budget vs. actuals
azerp-label-menu-accounting-tax-report-list = Tax reports
azerp-label-menu-accounting-datev-export-wizard = DATEV export
azerp-label-menu-accounting-report-center = Financial reports
azerp-label-menu-accounting-report-pl-statement = Profit and loss
azerp-label-menu-accounting-report-balance-sheet = Balance sheet
azerp-label-menu-sales-company-list = Companies
azerp-label-menu-sales-contact-list = Contacts
azerp-label-menu-crm-opportunity-pipeline = Opportunities
azerp-label-menu-crm-activity-list = Activities
azerp-label-menu-sales-quote-list = Quotes
azerp-label-menu-sales-order-list = Sales orders
azerp-label-menu-sales-invoice-list = Invoices
azerp-label-menu-subscription-list = Subscriptions
azerp-label-menu-sales-promotion-list = Promotions
azerp-label-menu-sales-channel-list = Sales channels
azerp-label-menu-settings-discount-rule-list = Discount rules
azerp-label-menu-billing-subscription-list = Subscription billing
azerp-label-menu-billing-subscription-plan-list = Subscription plans
azerp-label-menu-procurement-supplier-list = Suppliers
azerp-label-menu-procurement-purchase-requisition-list = Purchase requisitions
azerp-label-menu-procurement-purchase-order-list = Purchase orders
azerp-label-menu-procurement-product-list = Products
azerp-label-menu-procurement-product-category-list = Product categories
azerp-label-menu-inventory-stock-level-list = Stock levels
azerp-label-menu-inventory-warehouse-list = Warehouses
azerp-label-menu-inventory-count-list = Stock counts
azerp-label-menu-returns-rma-list = Returns
azerp-label-menu-banking-account-list = Bank accounts
azerp-label-menu-manufacturing-bom-list = Bills of materials
azerp-label-menu-manufacturing-routing-list = Routings
azerp-label-menu-manufacturing-work-center-list = Work centers
azerp-label-menu-manufacturing-work-order-list = Work orders
azerp-label-menu-quality-plan-list = Quality plans
azerp-label-menu-quality-inspection-list = Inspections
azerp-label-menu-logistics-carrier-list = Carriers
azerp-label-menu-logistics-shipment-list = Shipments
azerp-label-menu-logistics-vehicle-list = Vehicles
azerp-label-menu-logistics-driver-list = Drivers
azerp-label-menu-pm-project-list = Projects
azerp-label-menu-pm-timesheet-user-view = My timesheet
azerp-label-menu-pm-expense-report-list = My expenses
azerp-label-menu-hr-employee-list = Employees
azerp-label-menu-hr-department-list = Departments
azerp-label-menu-hr-position-list = Positions
azerp-label-menu-hr-absence-list = Absences
azerp-label-menu-hr-requisition-list = Job requisitions
azerp-label-menu-hr-report-staffing-analysis = Staffing analysis
azerp-label-menu-hr-report-talent-matrix = Talent matrix
azerp-label-menu-support-ticket-list = Tickets
azerp-label-menu-comms-inbox-view = Inbox
azerp-label-menu-core-document-list = Documents
azerp-label-menu-settings-ecommerce-channel-list = Online shop channels
azerp-label-menu-import-job-list = Import jobs
azerp-label-menu-admin-user-list = Users
azerp-label-menu-admin-role-list = Roles
azerp-label-menu-admin-api-key-list = API keys
azerp-label-menu-admin-audit-log-list = Audit log
azerp-label-menu-settings-user-list = Users and access
azerp-label-menu-settings-role-list = Roles and permissions
azerp-label-menu-settings-api-key-list = API access
azerp-label-menu-settings-ui-profile-list = Screen profiles
azerp-label-menu-settings-number-sequence-list = Number sequences
azerp-label-menu-settings-payment-term-list = Payment terms
azerp-label-menu-settings-tax-rate-list = Tax rates
azerp-label-menu-settings-dunning-level-list = Dunning levels
azerp-label-menu-settings-custom-field-definition-list = Custom fields
azerp-label-menu-auth-mfa-setup-wizard = Two-step sign-in
## End of the sidebar
azerp-form-unsaved = The form is not saved. The same step again drops it.
