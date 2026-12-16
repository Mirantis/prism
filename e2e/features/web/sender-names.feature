@sender-names
Feature: A web chat that names its writer from the first message
  As the owner of an agent whose chat shows who wrote each message I want the agent to
  read the same names so that it knows who it talks to before a second person writes

  Background:
    Given I am logged in
    And I have a personal agent
    And the agent reads every sender's name and follows the operator's channel rules

  # One person writes, once. The name is only in the headers the ingress forwards, and the
  # last line of the reply is only in the operator's CHANNEL_PROMPT.
  Scenario: The agent knows the only writer's name in its first reply
    Given a web conversation titled "Sender names"
    When "Grace Åström", signed in as "person@example.com", sends "What is my first name? Start your reply with the line NAME=<my first name>, or NAME=UNKNOWN when you cannot tell." to the "Sender names" conversation
    And I open the "Sender names" conversation
    Then the agent reply contains "NAME=Grace"
    And the agent reply contains "RULES=OPERATOR"
    And no reply is an error
