Feature: Light and dark theme
  As a user I want the web UI in light or dark, chosen for me from my system
  setting until I choose one myself

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: The theme follows the system until I choose one
    Given my system prefers a light color scheme
    When I navigate to the profile page
    Then the page shows the light theme
    And the chosen theme is "System"
    When my system switches to a dark color scheme
    Then the page shows the dark theme
    When I choose the "Light" theme
    Then the page shows the light theme
    When my system switches to a dark color scheme
    And I reload the page
    Then the page shows the light theme
    And the chosen theme is "Light"
    When I choose the "System" theme
    Then the page shows the dark theme

  Scenario: Formatted text in my own message stays readable in the light theme
    Given my system prefers a light color scheme
    And a conversation where my message has a heading, bold text and inline code
    When I navigate to the agent chat page
    Then the heading, bold text and inline code of my message are readable on it
