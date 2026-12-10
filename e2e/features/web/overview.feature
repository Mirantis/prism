Feature: Overview setup checklist
  As a user I want the Overview to show what I have set up
  and what to do next, until everything is set up

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: A new agent starts with its first conversation
    When I navigate to the overview page
    Then the overview shows no LLM provider warning
    And the "conversation" setup step is not done
    And the "conversation" setup step is marked as next

  Scenario: An empty conversation does not count as the first one
    Given a conversation thread rooted at "/work/project-one"
    When I navigate to the overview page
    Then the "conversation" setup step is not done

  Scenario: A daily thread does not count as the first conversation
    Given a daily thread that no message has named
    When I navigate to the overview page
    Then the "conversation" setup step is not done

  Scenario: A step ticks off once it is done, and the next one is marked
    Given a conversation thread titled "Database Schema Migration" rooted at "/work/project-one"
    When I navigate to the overview page
    Then the "conversation" setup step is done
    And the "task" setup step is not done
    And the "task" setup step is marked as next

  Scenario: Only an active recurring task completes the scheduled-task step
    Given a scheduled task "Nudge" with the schedule "in 6 hours"
    When I navigate to the overview page
    Then the "task" setup step is not done
    Given a scheduled task "Morning brief" with the schedule "0 9 * * 1-5"
    When I navigate to the overview page
    Then the "task" setup step is done
    And the scheduled tasks created here are removed

  Scenario: A checklist that is complete when the page opens is hidden
    Given a conversation thread titled "Database Schema Migration" rooted at "/work/project-one"
    And a scheduled task "Morning brief" with the schedule "0 9 * * 1-5"
    And a webhook subscription "alerts" with the receiver on
    When I navigate to the overview page
    Then the overview shows the conversation "Database Schema Migration" and no setup checklist
    And the scheduled tasks created here are removed

  Scenario: A checklist finished since the last visit is hidden when the Overview opens again
    Given a conversation thread titled "Database Schema Migration" rooted at "/work/project-one"
    And a webhook subscription "alerts" with the receiver on
    When I navigate to the overview page
    Then the "task" setup step is marked as next
    When I open "Scheduled Tasks" from the sidebar
    Given a scheduled task "Morning brief" with the schedule "0 9 * * 1-5"
    When I open "Overview" from the sidebar
    Then the overview shows the conversation "Database Schema Migration" and no setup checklist
    And the scheduled tasks created here are removed
