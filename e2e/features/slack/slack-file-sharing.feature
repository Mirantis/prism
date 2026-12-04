@slack
Feature: Slack file sharing
  As a team member I want to share files with the agent in Slack
  and receive files it creates, without leaving Slack

  Background:
    Given a test Slack channel exists
    And the bot is invited to the channel
    And I link the channel to the agent via the UI

  Scenario: The agent reads a file uploaded in a channel
    When I upload a file named "brief.txt" containing "The Slack code is SLACKIN42." mentioning the bot "read the attached file and reply with only the code in it"
    Then the bot should reply about the file within 90 seconds
    And the file reply should contain "SLACKIN42"

  Scenario: The agent reads a file posted earlier in the thread
    When I upload a file named "notes.txt" containing "The thread code is THREADIN7."
    And I reply in the file's thread mentioning the bot "read the file on the first message of this thread and reply with only the code in it"
    Then the bot should reply about the file within 90 seconds
    And the file reply should contain "THREADIN7"

  # @slow triples the per-test budget, which also has to cover the Background —
  # otherwise the 120s wait below and the 120s test timeout are the same number.
  @slow
  Scenario: The agent creates a file and shares it back to the channel
    When I send a message mentioning the bot "Create a file named result.txt whose exact contents are SLACKOUT7, then share that file with me."
    Then the bot should share a file named "result.txt" in the thread within 120 seconds
    And the shared file should contain "SLACKOUT7"

  # Slack's image block refuses an SVG: the reply keeps the image's description,
  # and the SVG follows it as a file in the thread.
  @slow
  Scenario: The agent shows an SVG inside its reply as its description and a file
    When I send a message mentioning the bot "Run this exact shell command: printf '%s' 'PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIyNCIgaGVpZ2h0PSIyNCI+PHJlY3Qgd2lkdGg9IjI0IiBoZWlnaHQ9IjI0IiBmaWxsPSIjZTAzMjU2Ii8+PC9zdmc+' | base64 -d > chart.svg. Then reply in three lines: the word PRISMBEFORE, then the image chart.svg shown inside your reply with the description PRISMCHART, then the word PRISMAFTER."
    Then the bot should share a file named "chart.svg" in the thread within 120 seconds
    And the shared file should contain "http://www.w3.org/2000/svg"
    And the bot's reply between "PRISMBEFORE" and "PRISMAFTER" should show "PRISMCHART" with no image block
