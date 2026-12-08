Feature: Telemetry notice
  As someone whose Prism sends usage data to Mirantis I want to be told so once,
  with how to turn it off, so that I can decide whether to keep it on (no LLM call)

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: The web UI shows the telemetry notice until it is dismissed
    Given no client has shown the telemetry notice
    When I navigate to the overview page
    Then the telemetry notice links to what is sent
    When I dismiss the telemetry notice
    And I open the overview page again
    Then the telemetry notice is not shown
