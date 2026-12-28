Feature: Voice calls of a group chat
  As a group of people and agents
  We want an agent on our call to know who speaks, to answer when we mean it, and to leave
  what was said in the group chat, so everyone can read it there afterwards

  Background:
    Given I have a personal agent

  Scenario: The agent tells two people apart, answers the one who means it, and the words become messages
    Given the agent is in the group "Launch" with the agent "Peter"
    And "Ada" follows the group in an app
    When the call server puts the agent on a call with "Ada", "Ben" and the agent "Peter"
    And the app of "Ada" says that its person is on the call
    And "Ada" asks this agent something on the call
    Then the call server gets the question under the name of "Ada"
    And the agent knew that "Ada" spoke, a person who is signed in
    And the call server gets the agent's voice and the words it said
    When "Ben" asks somebody else something on the call
    Then the call server gets the question under the name of "Ben"
    And the agent knew that "Ben" spoke, a person who is not signed in
    And the agent says nothing to it
    When the call server ends the call
    Then the agent has left the call
    And the app of "Ada" shows what "Ada", the agent and "Ben" said as messages of the group
