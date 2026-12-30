import XCTest

final class BoarNoteUITests: XCTestCase {
    override func setUpWithError() throws { continueAfterFailure = false }

    func testListButtonsConvertTheCurrentItem() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset"]
        app.launch()
        let compose = app.buttons["New note"]
        XCTAssertTrue(compose.waitForExistence(timeout: 10))
        compose.tap()
        let field = app.textViews["Note text"]
        let checklist = app.buttons["Checklist"]
        XCTAssertTrue(checklist.waitForExistence(timeout: 5))
        field.typeText("  * Caffè")
        checklist.tap()
        field.typeText("!")
        XCTAssertEqual(field.value as? String, "  * [ ] Caffè!")
        checklist.tap()
        XCTAssertEqual(field.value as? String, "  * [ ] Caffè!")
        app.buttons["Bullet list"].tap()
        XCTAssertEqual(field.value as? String, "  * Caffè!")
        field.typeText("\n")
        field.typeText("[X] Next")
        XCTAssertEqual(field.value as? String, "  * Caffè!\n  * [X] Next")
        app.buttons["Bullet list"].tap()
        XCTAssertEqual(field.value as? String, "  * Caffè!\n  * Next")
    }

    func testReturnAtStartOfHeadingKeepsItsMarker() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset"]
        app.launch()
        let compose = app.buttons["New note"]
        XCTAssertTrue(compose.waitForExistence(timeout: 10))
        compose.tap()
        let field = app.textViews["Note text"]
        XCTAssertTrue(app.buttons["Checklist"].waitForExistence(timeout: 5))
        field.typeText("## Hi")
        field.typeKey(XCUIKeyboardKey.leftArrow.rawValue, modifierFlags: [])
        field.typeKey(XCUIKeyboardKey.leftArrow.rawValue, modifierFlags: [])
        field.typeText("\n")
        XCTAssertEqual(field.value as? String, "\n## Hi")
        field.typeText("Say ")
        XCTAssertEqual(field.value as? String, "\n## Say Hi")
    }

    func testStickyTitleReturnsToTopInBothThemes() {
        let app = XCUIApplication()
        for appearance in [[], ["--dark"]] {
            app.launchArguments = ["--demo", "--note"] + appearance
            app.launch()
            let field = app.textViews["Note text"]
            let navigationBar = app.navigationBars.firstMatch
            let title = navigationBar.buttons["Sticky note title"]
            XCTAssertTrue(field.waitForExistence(timeout: 10))
            func checkTitle(scrolling view: XCUIElement) {
                XCTAssertFalse(title.exists)
                view.swipeUp()
                let visible = XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: title)
                XCTAssertEqual(XCTWaiter.wait(for: [visible], timeout: 5), .completed)
                XCTAssertEqual(title.label, "Welcome to Boar Note for iOS")
                let back = navigationBar.buttons.element(boundBy: 0)
                let share = navigationBar.buttons["Share note"]
                XCTAssertLessThanOrEqual(back.frame.maxX, title.frame.minX)
                XCTAssertLessThanOrEqual(title.frame.maxX, share.frame.minX)
                XCTAssertEqual(title.frame.midY, share.frame.midY, accuracy: 3)
                title.tap()
                let hidden = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: title)
                XCTAssertEqual(XCTWaiter.wait(for: [hidden], timeout: 5), .completed)
            }
            checkTitle(scrolling: field)

            app.buttons["Note options"].tap()
            app.buttons["Make read-only"].tap()
            let reader = app.scrollViews.firstMatch
            XCTAssertTrue(reader.waitForExistence(timeout: 5))
            checkTitle(scrolling: reader)
            app.terminate()
        }
    }

    func testImagePickerOpensFromKeyboardInsertMenu() {
        let app = XCUIApplication()
        app.launchArguments = ["--demo", "--note", "--focus-editor"]
        app.launch()
        let insert = app.buttons["Insert Markdown"]
        XCTAssertTrue(insert.waitForExistence(timeout: 10))
        insert.tap()
        XCTAssertTrue(app.buttons["Note link"].exists)
        let addImage = app.buttons["Add image"]
        XCTAssertTrue(addImage.waitForExistence(timeout: 5))
        addImage.tap()
        XCTAssertTrue(app.buttons["Cancel"].waitForExistence(timeout: 10))
        app.buttons["Cancel"].tap()
        XCTAssertTrue(app.textViews["Note text"].waitForExistence(timeout: 5))
    }

    func testNewNotePersistsAfterRelaunch() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset"]
        app.launch()
        let compose = app.buttons["New note"]
        XCTAssertTrue(compose.waitForExistence(timeout: 10))
        compose.tap()
        let field = app.textViews["Note text"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.tap()
        field.typeText("# A quiet idea\n\nI want to keep this.\n\n#work/ideas")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(app.buttons["New note"].waitForExistence(timeout: 5))
        app.terminate()
        app.launchArguments = ["--ui-test"]
        app.launch()
        XCTAssertTrue(app.staticTexts["A quiet idea"].waitForExistence(timeout: 10))
        app.buttons["Show sidebar"].tap()
        XCTAssertTrue(app.buttons["collection-work"].waitForExistence(timeout: 5))
    }

    func testDeleteFromICloudIsAvailableOnlyForOwnedWorkspaces() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset", "--ui-test-icloud-delete"]
        app.launch()
        let sidebar = app.buttons["Show sidebar"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let settings = app.buttons["Settings"]
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        settings.tap()
        let workspaces = app.buttons["Workspaces"]
        XCTAssertTrue(workspaces.waitForExistence(timeout: 5))
        workspaces.tap()
        app.buttons["Open from Cloud"].tap()
        let delete = app.buttons["Delete Default from iCloud"]
        XCTAssertTrue(delete.waitForExistence(timeout: 5))
        let local = app.buttons["Default, On this device"]
        XCTAssertTrue(local.exists)
        XCTAssertFalse(local.isEnabled)
        XCTAssertTrue(app.buttons["Shared project"].exists)
        XCTAssertFalse(app.buttons["Delete Shared project from iCloud"].exists)
        XCTAssertTrue(delete.isEnabled)
        let screenshot = XCTAttachment(screenshot: app.screenshot())
        screenshot.name = "iCloud workspace actions"
        screenshot.lifetime = .keepAlways
        add(screenshot)
        delete.tap()
        let confirm = app.buttons["Delete from iCloud"]
        XCTAssertTrue(confirm.waitForExistence(timeout: 5))
        app.buttons["Cancel"].tap()
        XCTAssertTrue(confirm.waitForNonExistence(timeout: 5))
        XCTAssertTrue(delete.isEnabled)
    }

    func testWorkspaceTreeIsolatesNotesAndSettingsOpensSync() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset"]
        app.launch()
        XCTAssertTrue(app.buttons["Show sidebar"].waitForExistence(timeout: 10))
        app.buttons["Show sidebar"].tap()
        let defaultWorkspace = app.buttons["workspace-default"]
        XCTAssertTrue(defaultWorkspace.waitForExistence(timeout: 10))
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.96, dy: 0.5)).tap()
        XCTAssertTrue(app.buttons["Show sidebar"].waitForExistence(timeout: 5))
        XCTAssertTrue(defaultWorkspace.waitForNonExistence(timeout: 5))
        app.buttons["Show sidebar"].tap()
        let sidebarReady = XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: defaultWorkspace)
        XCTAssertEqual(XCTWaiter.wait(for: [sidebarReady], timeout: 5), .completed)
        let settings = app.buttons["Settings"]
        settings.tap()
        let manage = app.buttons["Workspaces"]
        XCTAssertTrue(manage.waitForExistence(timeout: 5))
        manage.tap()
        XCTAssertFalse(app.buttons["Export workspace"].exists)
        XCTAssertFalse(app.buttons["Delete workspace"].exists)
        let openFromCloud = app.buttons["Open from Cloud"]
        XCTAssertTrue(openFromCloud.waitForExistence(timeout: 5))
        openFromCloud.tap()
        XCTAssertTrue(app.navigationBars["Open from Cloud"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Find workspaces"].exists)
        let provider = app.descendants(matching: .any)["cloud-provider"].firstMatch
        XCTAssertTrue(provider.waitForExistence(timeout: 5))
        provider.tap()
        app.buttons["iCloud"].tap()
        XCTAssertTrue(app.textFields["Invitation link (optional)"].waitForExistence(timeout: 5))
        provider.tap()
        app.buttons["Dropbox"].tap()
        let access = app.descendants(matching: .any)["dropbox-access"].firstMatch
        XCTAssertTrue(access.waitForExistence(timeout: 5))
        access.tap()
        app.buttons["Full Dropbox"].tap()
        XCTAssertTrue(app.textFields["dropbox-folder"].waitForExistence(timeout: 5))
        app.buttons["Back"].tap()
        let name = app.textFields["Name"]
        XCTAssertTrue(name.waitForExistence(timeout: 5))
        name.tap()
        name.typeText("Research")
        XCTAssertTrue(app.buttons["Open from Cloud"].exists)
        XCTAssertFalse(app.textFields["Existing workspace ID (optional)"].exists)
        app.buttons["Create workspace"].tap()
        XCTAssertTrue(app.staticTexts["No notes here"].waitForExistence(timeout: 8))

        app.buttons["Show sidebar"].tap()
        let sync = app.buttons["Workspace Sync"]
        let visible = XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: settings)
        XCTAssertEqual(XCTWaiter.wait(for: [visible], timeout: 5), .completed)
        settings.tap()
        sync.tap()
        XCTAssertTrue(app.navigationBars["Workspace Sync"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["Research"].exists)
        XCTAssertTrue(app.buttons["Export workspace"].exists)
        XCTAssertTrue(app.buttons["Delete workspace"].exists)
        app.buttons["Done"].tap()
        defaultWorkspace.tap()
        XCTAssertTrue(app.staticTexts["Welcome to Boar Note for iOS"].waitForExistence(timeout: 8))

        app.terminate()
        app.launchArguments = ["--ui-test", "--ui-test-workspace-busy", "--dark"]
        app.launch()
        XCTAssertTrue(app.buttons["Show sidebar"].waitForExistence(timeout: 10))
        app.buttons["Show sidebar"].tap()
        let defaultWorkspaceVisible = XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: defaultWorkspace)
        XCTAssertEqual(XCTWaiter.wait(for: [defaultWorkspaceVisible], timeout: 5), .completed)
        let research = app.buttons["Research"]
        XCTAssertTrue(research.waitForExistence(timeout: 5))
        XCTAssertTrue(research.isEnabled)
        XCTAssertTrue(defaultWorkspace.isSelected)
        research.tap()
        XCTAssertTrue(app.staticTexts["No notes here"].waitForExistence(timeout: 8))

        app.buttons["Show sidebar"].tap()
        XCTAssertTrue(defaultWorkspace.waitForExistence(timeout: 5))
        settings.tap()
        XCTAssertTrue(manage.waitForExistence(timeout: 5))
        manage.tap()
        XCTAssertTrue(openFromCloud.isEnabled)
        openFromCloud.tap()
        XCTAssertTrue(app.navigationBars["Open from Cloud"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Find workspaces"].isEnabled)
        XCTAssertTrue(provider.isEnabled)
        provider.tap()
        app.buttons["iCloud"].tap()
        XCTAssertTrue(app.textFields["Invitation link (optional)"].waitForExistence(timeout: 5))
        app.buttons["Back"].tap()
        let defaultInSettings = app.collectionViews.buttons["Default"]
        XCTAssertTrue(defaultInSettings.waitForExistence(timeout: 5))
        XCTAssertTrue(defaultInSettings.isEnabled)
        defaultInSettings.tap()
        XCTAssertTrue(app.staticTexts["Welcome to Boar Note for iOS"].waitForExistence(timeout: 8))

        app.terminate()
        app.launchArguments = ["--ui-test"]
        app.launch()
        XCTAssertTrue(app.buttons["Show sidebar"].waitForExistence(timeout: 10))
        app.buttons["Show sidebar"].tap()
        XCTAssertTrue(defaultWorkspace.waitForExistence(timeout: 5))
        XCTAssertTrue(research.waitForExistence(timeout: 5))
        research.tap()
        XCTAssertTrue(app.staticTexts["No notes here"].waitForExistence(timeout: 8))

        app.buttons["Show sidebar"].tap()
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        settings.tap()
        sync.tap()
        let delete = app.buttons["Delete workspace"]
        XCTAssertTrue(delete.waitForExistence(timeout: 5))
        delete.tap()
        let confirmDelete = app.sheets["Delete workspace?"].buttons["Delete workspace"]
        XCTAssertTrue(confirmDelete.waitForExistence(timeout: 5))
        confirmDelete.tap()
        XCTAssertTrue(app.staticTexts["Welcome to Boar Note for iOS"].waitForExistence(timeout: 8))
        app.buttons["Show sidebar"].tap()
        XCTAssertTrue(defaultWorkspace.waitForExistence(timeout: 5))
        XCTAssertFalse(research.exists)
    }

    func testSettingsReportsSyncError() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset", "--ui-test-sync-error", "--sidebar"]
        app.launch()
        let settings = app.buttons["Settings"]
        let defaultWorkspace = app.buttons["workspace-default"]
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        XCTAssertNotEqual(settings.value as? String, "Sync error")
        XCTAssertEqual(defaultWorkspace.value as? String, "Sync error")
        settings.tap()
        XCTAssertTrue(app.buttons["Workspace Sync"].waitForExistence(timeout: 5))
        app.buttons["Workspaces"].tap()
        let name = app.textFields["Name"]
        XCTAssertTrue(name.waitForExistence(timeout: 5))
        name.tap()
        name.typeText("Other workspace")
        app.buttons["Create workspace"].tap()
        XCTAssertTrue(app.buttons["Other workspace"].waitForExistence(timeout: 10))
        XCTAssertEqual(defaultWorkspace.value as? String, "Sync error")
        XCTAssertNotEqual(settings.value as? String, "Sync error")
    }

    func testSidebarGroupsWorkspaceFiltersAndKeepsSettingsAtTheBottom() {
        let app = XCUIApplication()
        app.launchArguments = ["--demo", "--sidebar", "--dark"]
        app.launch()
        let tag = app.buttons["collection-projects"]
        XCTAssertTrue(tag.waitForExistence(timeout: 10))
        let filters = ["Today", "This Week", "Locked", "Pinned"].map { app.buttons["collection-" + $0] }
        let heading = app.staticTexts["Tags"]
        XCTAssertTrue(heading.exists)
        XCTAssertTrue(filters.allSatisfy(\.exists))
        XCTAssertLessThan(filters[3].frame.maxY, heading.frame.minY)
        XCTAssertLessThan(heading.frame.maxY, tag.frame.minY)
        for filter in ["This Month", "This Year", "Untagged", "Todo"] {
            XCTAssertFalse(app.buttons["collection-" + filter].exists)
        }
        app.buttons["Collapse workspace"].tap()
        XCTAssertFalse(tag.exists)
        XCTAssertFalse(heading.exists)
        XCTAssertFalse(filters[0].exists)
        XCTAssertTrue(app.buttons["collection-Trash"].exists)
        app.buttons["Expand workspace"].tap()
        XCTAssertTrue(tag.exists)
        XCTAssertFalse(app.buttons["workspace-selector"].exists)
        XCTAssertFalse(app.buttons["workspace-sync"].exists)
        filters[1].tap()
        XCTAssertTrue(app.buttons["Show sidebar"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["This Week"].exists)
        app.buttons["Show sidebar"].tap()
        let settings = app.buttons["Settings"]
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        XCTAssertGreaterThan(settings.frame.minY, app.buttons["collection-Trash"].frame.maxY)
        settings.tap()
        let about = app.buttons["About"]
        XCTAssertTrue(about.waitForExistence(timeout: 5))
        about.tap()
        XCTAssertTrue(app.navigationBars["About"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["Version"].exists)
        for label in ["Boar Note website", "Source code on GitHub", "Support", "Privacy policy", "License"] {
            XCTAssertTrue(app.descendants(matching: .any)[label].firstMatch.exists)
        }
        app.buttons["Back"].tap()
        let sidebar = app.buttons["Sidebar"]
        sidebar.tap()
        let year = app.switches["sidebar-filter-thisYear"]
        let today = app.switches["sidebar-filter-today"]
        XCTAssertTrue(year.waitForExistence(timeout: 5))
        XCTAssertEqual(year.value as? String, "0")
        year.coordinate(withNormalizedOffset: CGVector(dx: 0.94, dy: 0.5)).tap()
        today.coordinate(withNormalizedOffset: CGVector(dx: 0.94, dy: 0.5)).tap()
        XCTAssertEqual(year.value as? String, "1")
        XCTAssertEqual(today.value as? String, "0")
        app.buttons["Done"].tap()
        XCTAssertTrue(app.buttons["collection-This Year"].waitForExistence(timeout: 5))
        XCTAssertFalse(filters[0].exists)

        app.terminate()
        app.launch()
        XCTAssertTrue(app.buttons["collection-This Year"].waitForExistence(timeout: 5))
        XCTAssertFalse(filters[0].exists)
        settings.tap()
        sidebar.tap()
        XCTAssertTrue(year.waitForExistence(timeout: 5))
        year.coordinate(withNormalizedOffset: CGVector(dx: 0.94, dy: 0.5)).tap()
        today.coordinate(withNormalizedOffset: CGVector(dx: 0.94, dy: 0.5)).tap()
        app.buttons["Done"].tap()
        XCTAssertTrue(filters[0].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["collection-This Year"].exists)
    }

    func testTrashSwipesRestoreAndPermanentlyDelete() {
        let app = XCUIApplication()
        for appearance in [[], ["--dark"]] {
            app.launchArguments = ["--ui-test", "--ui-test-reset"] + appearance
            app.launch()
            let note = app.staticTexts["Welcome to Boar Note for iOS"]
            let empty = app.staticTexts["No notes here"]
            func select(_ collection: String) {
                app.buttons["Show sidebar"].tap()
                let id = collection == "Notes" ? "workspace-default" : "collection-\(collection)"
                app.buttons[id].tap()
            }
            func swipeNote(from start: CGFloat, to end: CGFloat) {
                let y = (note.frame.midY - app.frame.minY) / app.frame.height
                let origin = app.coordinate(withNormalizedOffset: CGVector(dx: start, dy: y))
                let destination = app.coordinate(withNormalizedOffset: CGVector(dx: end, dy: y))
                origin.press(forDuration: 0.05, thenDragTo: destination, withVelocity: .fast, thenHoldForDuration: 0)
            }

            XCTAssertTrue(note.waitForExistence(timeout: 10))
            swipeNote(from: 0.9, to: 0.1)
            XCTAssertTrue(empty.waitForExistence(timeout: 5))
            select("Trash")
            XCTAssertTrue(note.waitForExistence(timeout: 5))
            swipeNote(from: 0.1, to: 0.9)
            XCTAssertTrue(empty.waitForExistence(timeout: 5))

            select("Notes")
            XCTAssertTrue(note.waitForExistence(timeout: 5))
            swipeNote(from: 0.9, to: 0.1)
            XCTAssertTrue(empty.waitForExistence(timeout: 5))
            select("Trash")
            XCTAssertTrue(note.waitForExistence(timeout: 5))
            swipeNote(from: 0.9, to: 0.1)
            XCTAssertTrue(empty.waitForExistence(timeout: 5))
            select("Notes")
            XCTAssertTrue(empty.waitForExistence(timeout: 5))
            XCTAssertFalse(note.exists)
            app.terminate()
        }
    }

    func testSelectMultipleNotesMovesRestoresAndPermanentlyDeletesThem() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset", "--dark"]
        app.launch()
        let compose = app.buttons["New note"]
        XCTAssertTrue(compose.waitForExistence(timeout: 10))
        compose.tap()
        let editor = app.textViews["Note text"]
        XCTAssertTrue(editor.waitForExistence(timeout: 5))
        editor.typeText("Group selection note")
        app.navigationBars.buttons.element(boundBy: 0).tap()

        let welcome = app.staticTexts["Welcome to Boar Note for iOS"]
        let other = app.staticTexts["Group selection note"]
        let empty = app.staticTexts["No notes here"]
        func collection(_ name: String) {
            app.buttons["Show sidebar"].tap()
            let id = name == "Notes" ? "workspace-default" : "collection-\(name)"
            app.buttons[id].tap()
        }
        func selectBoth(trashed: Bool) {
            XCTAssertTrue(welcome.waitForExistence(timeout: 5))
            welcome.press(forDuration: 1)
            let select = app.buttons["Select"]
            XCTAssertTrue(select.waitForExistence(timeout: 5))
            if trashed {
                XCTAssertTrue(app.buttons["Restore from Trash"].exists)
                XCTAssertTrue(app.buttons["Delete permanently"].exists)
                XCTAssertFalse(app.buttons["Duplicate note"].exists)
                XCTAssertFalse(app.buttons["Pin to top"].exists)
            }
            select.tap()
            let one = trashed ? app.staticTexts["1 selected"] : app.buttons["1 note selected"]
            XCTAssertTrue(one.waitForExistence(timeout: 5))
            other.tap()
            let two = trashed ? app.staticTexts["2 selected"] : app.buttons["2 notes selected"]
            XCTAssertTrue(two.waitForExistence(timeout: 5))
        }
        func selectionAction(_ name: String) {
            app.buttons["2 notes selected"].tap()
            XCTAssertTrue(app.buttons["Move to Trash"].exists)
            XCTAssertTrue(app.buttons["Pin to top"].exists)
            XCTAssertTrue(app.buttons["Make read-only"].exists)
            XCTAssertTrue(app.buttons["Archive"].exists)
            app.buttons[name].tap()
        }

        selectBoth(trashed: false)
        selectionAction("Pin to top")
        collection("Pinned")
        selectBoth(trashed: false)
        selectionAction("Make read-only")
        welcome.press(forDuration: 1)
        XCTAssertTrue(app.buttons["Allow editing"].waitForExistence(timeout: 5))
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.05, dy: 0.85)).tap()
        selectBoth(trashed: false)
        selectionAction("Move to Trash")
        XCTAssertTrue(empty.waitForExistence(timeout: 5))
        collection("Trash")
        XCTAssertTrue(welcome.waitForExistence(timeout: 5))
        welcome.tap()
        let options = app.buttons["Note options"]
        XCTAssertTrue(options.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["Share note"].exists)
        options.tap()
        XCTAssertTrue(app.buttons["Restore from Trash"].exists)
        XCTAssertTrue(app.buttons["Delete permanently"].exists)
        XCTAssertFalse(app.buttons["Duplicate note"].exists)
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.05, dy: 0.65)).tap()
        app.navigationBars.buttons.element(boundBy: 0).tap()
        selectBoth(trashed: true)
        app.buttons["Restore"].tap()
        XCTAssertTrue(empty.waitForExistence(timeout: 5))

        collection("Notes")
        selectBoth(trashed: false)
        selectionAction("Archive")
        XCTAssertTrue(empty.waitForExistence(timeout: 5))
        app.buttons["Show sidebar"].tap()
        app.buttons["Archive"].tap()
        selectBoth(trashed: false)
        selectionAction("Move to Trash")
        XCTAssertTrue(empty.waitForExistence(timeout: 5))
        collection("Trash")
        selectBoth(trashed: true)
        app.buttons["Delete permanently"].tap()
        XCTAssertTrue(app.staticTexts["Delete 2 notes permanently?"].waitForExistence(timeout: 5))
        app.sheets.buttons["Delete permanently"].tap()
        XCTAssertTrue(empty.waitForExistence(timeout: 5))
        collection("Notes")
        XCTAssertTrue(empty.waitForExistence(timeout: 5))
    }

    func testWelcomeEditsInPlaceAndHidesOnlyTheKeyboard() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--demo", "--note"]
        app.launch()
        let field = app.textViews["Note text"]
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        XCTAssertTrue((field.value as? String)?.contains("Welcome to Boar Note for iOS") == true)
        XCTAssertFalse(app.buttons["Edit note"].exists)
        XCTAssertFalse(app.buttons["Bold"].exists)

        field.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: 120, dy: 39)).tap()
        XCTAssertTrue(app.buttons["Bold"].waitForExistence(timeout: 5))
        field.typeText(" Inline edit")
        XCTAssertTrue((field.value as? String)?.contains("Inline edit") == true)
        app.buttons["Hide keyboard"].tap()
        XCTAssertTrue(field.exists)
        XCTAssertFalse(app.buttons["Bold"].exists)
        XCTAssertFalse(app.buttons["Done editing"].exists)
    }

    func testTableCellsAndRichBlocksStayInTheNote() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--demo", "--note"]
        app.launch()
        let note = app.textViews["Note text"]
        XCTAssertTrue(note.waitForExistence(timeout: 10))
        let cell = app.textFields["Row 1, column 2"]
        for _ in 0..<12 where !cell.isHittable { app.swipeUp() }
        XCTAssertTrue(cell.isHittable)
        cell.tap()
        cell.typeText(" here")
        XCTAssertTrue((cell.value as? String)?.contains("here") == true)
        XCTAssertTrue(note.exists)
        let table = app.buttons["Table options"]
        XCTAssertTrue(table.waitForExistence(timeout: 5))
        table.tap()
        let insert = app.buttons["Insert row below"]
        XCTAssertTrue(insert.waitForExistence(timeout: 5))
        insert.tap()
        XCTAssertTrue(app.textFields["Row 4, column 1"].exists)

        table.tap()
        app.buttons["Show Markdown"].tap()
        XCTAssertFalse(cell.exists)
        XCTAssertTrue(note.exists)
        app.buttons["Hide keyboard"].tap()
        XCTAssertFalse(cell.exists)
        table.tap()
        app.buttons["Show Table"].tap()
        XCTAssertTrue(cell.waitForExistence(timeout: 5))
        XCTAssertTrue((cell.value as? String)?.contains("here") == true)

        let diagram = app.images["Mermaid diagram"]
        for _ in 0..<20 where !diagram.isHittable { app.swipeUp() }
        XCTAssertTrue(diagram.isHittable)
    }

    func testEncryptedNoteLocksAndReopens() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset"]
        app.launch()
        let compose = app.buttons["New note"]
        XCTAssertTrue(compose.waitForExistence(timeout: 10))
        compose.tap()
        let field = app.textViews["Note text"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.typeText("# Brief\n\nPrivate text.")
        app.buttons["Hide keyboard"].tap()
        app.buttons["Note options"].tap()
        let lock = app.buttons["Lock note"]
        XCTAssertTrue(lock.waitForExistence(timeout: 5))
        lock.tap()
        let password = app.secureTextFields["Password"]
        XCTAssertTrue(password.waitForExistence(timeout: 5))
        password.tap()
        password.typeText("my test passphrase")
        let confirmation = app.secureTextFields["Confirm password"]
        confirmation.tap()
        confirmation.typeText("my test passphrase")
        app.buttons["Lock"].tap()
        let unlockNote = app.buttons["Unlock note"]
        XCTAssertTrue(unlockNote.waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts["Private text."].exists)
        unlockNote.tap()
        XCTAssertTrue(password.waitForExistence(timeout: 5))
        password.tap()
        password.typeText("my test passphrase")
        app.buttons["Unlock"].tap()
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        XCTAssertTrue((field.value as? String)?.contains("Private text.") == true)
    }


    func testSectionLinkScrollsInEditorAndReader() {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset"]
        app.launch()
        let compose = app.buttons["New note"]
        XCTAssertTrue(compose.waitForExistence(timeout: 10))
        compose.tap()
        let field = app.textViews["Note text"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.typeText("[Jump to section](#caffe)\n\n" + String(repeating: "x\n", count: 40) + "\n## Caffe")
        app.buttons["Hide keyboard"].tap()
        let title = app.buttons["Sticky note title"]
        if title.exists { title.tap() }
        XCTAssertTrue(title.waitForNonExistence(timeout: 5))
        field.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: 65, dy: 38)).tap()
        XCTAssertTrue(title.waitForExistence(timeout: 5))
        title.tap()
        XCTAssertTrue(title.waitForNonExistence(timeout: 5))

        app.buttons["Note options"].tap()
        app.buttons["Make read-only"].tap()
        let link = app.descendants(matching: .any)["Jump to section"].firstMatch
        XCTAssertTrue(link.waitForExistence(timeout: 5))
        link.tap()
        XCTAssertTrue(app.staticTexts["Caffe"].waitForExistence(timeout: 5))
        XCTAssertTrue(title.waitForExistence(timeout: 5))
    }

    func testWikiLinkOpensAnotherNote() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--ui-test-reset"]
        app.launch()
        let compose = app.buttons["New note"]
        XCTAssertTrue(compose.waitForExistence(timeout: 10))
        let field = app.textViews["Note text"]
        compose.tap()
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.typeText("# Trip plans\n\nThe destination.")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(compose.waitForExistence(timeout: 5))
        compose.tap()
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.typeText("[[Trip plans|Open the itinerary]]")
        app.buttons["Hide keyboard"].tap()
        field.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: 90, dy: 38)).tap()
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        let arrived = NSPredicate(format: "value CONTAINS %@", "The destination.")
        expectation(for: arrived, evaluatedWith: field)
        waitForExpectations(timeout: 5)
    }

}
