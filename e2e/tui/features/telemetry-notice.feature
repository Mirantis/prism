Feature: Telemetry notice
  As someone whose Prism sends usage data to Mirantis I want prism to tell me so
  once, with how to turn it off, so that I can decide whether to keep it on
  (no LLM call)

  Scenario: prism shows the telemetry notice at its first start only
    When I start prism against a runtime whose telemetry goes to the Prism team
    Then prism shows the telemetry notice with a link to the docs
    When I start prism again
    Then prism does not show the telemetry notice

  Scenario: leaving the --resume picker does not count as showing the notice
    Given a prior conversation thread exists
    When I start prism with --resume against a runtime whose telemetry goes to the Prism team
    And I press Escape in the picker
    Then the runtime has not recorded the notice as shown
    When I start prism again
    Then prism shows the telemetry notice with a link to the docs
