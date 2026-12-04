Feature: Scheduled tasks that run a workflow
  As a user I want a scheduled task to run code steps before an agent step,
  so a run with nothing to report makes no model call

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: A code step ends the run with no model call, and an agent step reports what it found
    Given the workspace file "queue.txt" is empty
    When I navigate to the agent chat page
    And I type "Use your schedule_task tool to create a task named 'queue-watch' with the schedule '* * * * *', deliverTo 'chat', the instruction 'Report new queue lines', and a workflow that starts at 'check' with two steps. Step 1: id 'check', name 'Check the queue', kind 'code', next ['report'], and this exact code: const out = await shell('cat queue.txt'); const lines = out.stdout.trim(); return lines ? { next: 'report', output: lines } : { next: 'end' }; Step 2: id 'report', name 'Report', kind 'agent', prompt 'Reply with exactly QUEUE_REPORT followed by the queue lines in the data, and nothing else.' Then briefly tell me you created it." in the chat input
    And I send the message
    Then the task "queue-watch" has the code step "check" and the agent step "report"
    When I navigate to the scheduled tasks page
    And I open the workflow of the task "queue-watch"
    Then the workflow shows the code step "Check the queue" and the agent step "Report"
    And the step "Check the queue" goes to "Report"
    And the task "queue-watch" runs with no model call
    When the line "Q-7" is added to the workspace file "queue.txt"
    Then a scheduled-task message containing "QUEUE_REPORT" is delivered
    And the "QUEUE_REPORT" message names "Q-7" and not "Q-8"
