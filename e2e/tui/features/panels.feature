Feature: CLI interactive panels
  As a user I want the /tasks and /config panels to open and operate
  (panel state is seeded and verified via the runtime's REST API)

  Scenario: /tasks opens an empty panel
    When I open the tasks panel
    Then I see "Tasks"
    And I see "No tasks"

  Scenario: /tasks lists a seeded task and deletes it via the UI
    Given a cron task "E2E Daily Report" exists
    When I open the tasks panel
    Then I see "E2E Daily Report"
    When I delete the selected task and confirm
    Then I see "No tasks"
    And no cron tasks remain

  Scenario: /tasks edits the selected task
    Given a cron task "E2E Daily Report" exists
    When I open the tasks panel
    Then I see "E2E Daily Report"
    When I edit the selected task and add " edited" to its instruction
    Then I see "Tasks"
    And the task "E2E Daily Report" is saved with the instruction "noop edited"

  Scenario: /tasks saves the form on Shift+Enter with the fields as typed
    Given a cron task "E2E Daily Report" exists
    When I open the tasks panel
    Then I see "E2E Daily Report"
    When I edit the selected task, add " edited" to its instruction, move back one character and press Shift+Enter
    Then I see "Tasks"
    And the task "E2E Daily Report" is saved with the instruction "noop edited"

  Scenario: /tasks shows an event-triggered task's check in its edit form
    Given an event-triggered task "E2E Order watch" runs "cat orders.jsonl" every 10 minutes
    When I open the tasks panel
    Then I see "E2E Order watch"
    When I edit the selected event-triggered task
    Then I see "Event-triggered task"
    And I see "cat orders.jsonl"
    And I see "Checks every 10 min"
    And I see "Next check"
    And I see "Not run yet"
    And I see "10 minutes"

  Scenario: /tasks shows the workflow of a task that has one
    Given a cron task "E2E Daily Report" with a workflow exists
    When I open the tasks panel
    Then I see "E2E Daily Report"
    And I see "w workflow"
    When I open the workflow of the selected task
    Then I see "Workflow · E2E Daily Report"
    And I see "[code] Check the queue"
    And I see "[agent] Report"
    And I see "→ end"

  Scenario: /tasks offers no workflow for a task that runs its instruction
    Given a cron task "E2E Daily Report" exists
    When I open the tasks panel
    Then I see "E2E Daily Report"
    And the panel offers no workflow

  Scenario: /tasks opens the create form
    When I open the tasks panel
    Then I see "No tasks"
    When I open the create form
    Then I see "New task"
    And I see "Name"
    And I see "Schedule"
    And I see "Instruction"
    And no cron tasks remain

  Scenario: /tasks creates a task only once it has an instruction
    When I open the tasks panel
    Then I see "No tasks"
    When I open the create form
    And I fill in the name "E2E Morning summary" and the schedule "0 5 * * *"
    And I press Enter
    Then no cron tasks remain
    When I fill in the instruction "noop" and press Enter
    Then the task "E2E Morning summary" is created with the instruction "noop"

  Scenario: /config shows identity, the focused file list, and the config docs
    When I open the config panel
    Then I see "Model"
    And I see "Files"
    And I see the config doc labels

  Scenario: Esc closes an open panel back to chat
    When I open the config panel
    Then I see "Model"
    When I press Escape
    Then the chat input is focused again
