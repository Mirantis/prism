Feature: Scheduled tasks that run when something new appears
  As a user I want a task that runs when its check finds a new item,
  so I hear about each new item without a model run on every check

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: A task triggered by event runs only for the new item
    Given the workspace file "orders.jsonl" lists the order "A-1"
    When I navigate to the agent chat page
    And I type "Use your schedule_task tool to create a task named 'order-watch' that has no schedule and the check command 'cat orders.jsonl'. Its instruction: 'Reply with exactly ORDER_ALERT followed by the id of each new order, and nothing else.' Deliver it to chat. Then briefly tell me you created it." in the chat input
    And I send the message
    Then the task "order-watch" is triggered by event with the check command "cat orders.jsonl"
    When I navigate to the scheduled tasks page
    Then the task "order-watch" shows the check command "cat orders.jsonl"
    When the order "B-2" is added to the workspace file "orders.jsonl"
    And I pause and resume the task "order-watch"
    Then a scheduled-task message containing "ORDER_ALERT" is delivered
    And the "ORDER_ALERT" message names "B-2" and not "A-1"
