@slack
Feature: Slack Heartbeat Trigger
  As a team member I want the agent to react to messages in a Slack
  channel without being @mentioned so it can act on operational alerts

  Scenario: Bot reacts to a non-mention message in a trigger channel
    Given a test Slack channel exists
    And the bot is invited to the channel
    And I link the channel to the agent via the UI
    And the channel is configured as a heartbeat trigger with throttle 0
    When I post "ALERT: production deployment failed at 14:32 UTC, action required" in the channel
    Then the bot should post a reply in the channel within 90 seconds
    And a HEARTBEAT-triggered agent message exists for the agent

  Scenario: Bot reacts to an alert whose details are in an attachment
    Given a test Slack channel exists
    And the bot is invited to the channel
    And I link the channel to the agent via the UI
    And the channel is configured as a heartbeat trigger with throttle 0
    When an app posts an attachment "ALERT: nightly backup failed at 03:10 UTC, action required" in the channel
    Then the bot should post a reply in the channel within 90 seconds

  Scenario: An owner leaves out other apps' messages on the Channels page
    Given a test Slack channel exists
    When I add a heartbeat trigger for the channel on the Channels page
    Then the trigger's switch for other apps' messages is on
    When I turn the trigger's switch for other apps' messages off
    And I reload the page
    Then the trigger's switch for other apps' messages is off
