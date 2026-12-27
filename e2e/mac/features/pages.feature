Feature: Tasks, Activity and extensions in the Mac app
  As a person I want to manage what the agent does on its own

  Scenario: Make a task, change it and turn it off
    When I choose "Tasks" in the menu
    And I press "New Task"
    And I fill "Name" with "Morning summary"
    And I fill "What to do" with "Summarize my mail"
    And I press "Schedule"
    Then the runtime has the task "Morning summary"
    When I press the switch "Morning summary"
    Then the task "Morning summary" is off

  Scenario: See the steps of a task
    When I choose "Tasks" in the menu
    And I press "New Task"
    And I fill "Name" with "Release notes"
    And I fill "What to do" with "Write the notes"
    And I press "Schedule"
    And the task "Release notes" gets the steps "Collect changes" and "Write the notes"
    And I open the steps of "Release notes"
    Then the steps "Collect changes" and "Write the notes" are in view
    And the step "Collect changes" has the details "Code step · Goes to Write the notes, or ends the run"
    When I press "Write the notes"
    Then the step "Write the notes" has the details "Agent step · Ends the run"

  Scenario: Make a webhook, change it and turn it off
    When I choose "Tasks" in the menu
    And I press "New Webhook"
    And I fill "Name" with "nightly/build"
    And I fill "What to do" with "Read the report and tell me what broke"
    Then I can't press "Create"
    When I fill "Header" with "X-Build-Token"
    And I fill "Secret" with "invented-secret"
    And I press "Create"
    Then the editor says what is wrong with the name
    When I fill the webhook's name with "nightly-build"
    And I create the webhook again
    Then the runtime has the webhook "nightly-build" with the header "X-Build-Token"
    When I press "edit-webhook:nightly-build"
    And I fill "Description" with "From the build server"
    And I press "Save"
    Then I see "From the build server"
    When I press the switch of the webhook "nightly-build"
    Then the webhook "nightly-build" is off

  Scenario: Choose the Slack channels of a scheduled task
    Given the Slack channel "#releases" is linked
    When I choose "Tasks" in the menu
    And I press "New Task"
    And I fill "Name" with "Weekly report"
    And I fill "What to do" with "Write what changed this week"
    And I send its messages to "Slack"
    And I press "#releases"
    And I press "Schedule"
    Then the task "Weekly report" posts to the channel "#releases"

  Scenario: See what a conversation cost
    Given I send "run the tests"
    And the agent says "All 412 tests passed"
    When I choose "Activity" in the menu
    And I open the part "Spending"
    And I open the only conversation that cost something
    And I open its only request
    Then I see "Agent replies"
    When I press "Open Conversation"
    Then the agent says "All 412 tests passed"

  Scenario: Change a task that waits for something new
    Given I send "watch the inbox"
    And the agent says "All 412 tests passed"
    When I choose "Tasks" in the menu
    And I press "Edit"
    Then the editor shows the check
    When I fill "What to do" with "Tell me who wrote and when"
    And I fill "Check every (minutes)" with "ten"
    And I press "Save"
    Then the editor says what is wrong with the interval
    When I set the interval to "10"
    And I save the task again
    Then the task "Watch the inbox" checks every 10 minutes

  Scenario: Edit a document of the agent and take the change back
    Given I open the document "userMd" in Settings
    When I fill "document-text" with "Likes short answers."
    And I fill "What changed" with "Said how to answer"
    And I press "document-save"
    Then the runtime's document "userMd" is "Likes short answers."
    When I press "History"
    Then the version "Said how to answer" is compared with the one before it
    When I restore the version before "Said how to answer"
    Then the runtime's document "userMd" is not "Likes short answers."

  Scenario: See what the agent used
    Given I send "run the tests"
    And the agent says "All 412 tests passed"
    When I choose "Activity" in the menu
    Then I see "Usage"
    When I open the part "Tool Calls"
    Then I see "Shell"

  Scenario: See what the agent used in a longer time
    Given I send "run the tests"
    And the agent says "All 412 tests passed"
    And every model call was three days ago
    When I choose "Activity" in the menu
    Then the page shows no model calls
    When I choose the time "Last 7 days"
    Then the page shows every model call

  Scenario: An extension's command and page
    When I install the extension "hello_command"
    And I send "/hello Ada"
    Then I see "Hello, Ada!"
    When I turn the extension "hello-command" off and on
    And I send "/hello Bo"
    Then I see "Hello, Bo!"
    When I install the extension "live_clock"
    And I press "Live clock"
    Then the window is called "Live clock"
    And the page shows rows

  Scenario: A button on an extension's page
    When I install the extension "tool_activity"
    And I send "run the tests"
    Then the agent says "All 412 tests passed"
    When I press "Tool activity"
    Then I see "Calls per tool"
    When I press "Reset"
    Then I do not see "Calls per tool"

  Scenario: An extension refuses a message and the person keeps the text
    When I install the extension "house_rules"
    And I send "Use this key: sk-0123456789abcdefghij"
    Then I see "refused"
    When I press "Edit"
    Then the composer holds "Use this key: sk-0123456789abcdefghij"
