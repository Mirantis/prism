Feature: Coding agent subscription usage
  As a user I want to see how much of my Claude or ChatGPT plan my coding agent
  has used, and no figure when the runtime knows none

  Background:
    Given I am logged in
    And I have a personal agent

  # A figure needs a signed-in plan and the provider's real usage service, so this
  # scenario covers the runtime with no subscription login.
  Scenario: The Coding agents card shows no usage figure when no plan reports one
    Given no coding agent holds a subscription login
    When I navigate to the profile page
    Then the runtime reports no coding agent's plan usage
    And no coding agent on the Profile page shows how much of its plan is used
