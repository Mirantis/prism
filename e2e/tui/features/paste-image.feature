Feature: Paste an image into the composer
  As a user of the terminal UI I want to paste an image, or the path of an image
  file, and see it staged with a thumbnail before I send it

  Scenario: Pasting the path of an image stages it with a thumbnail
    Given the CLI runs in a kitty terminal
    When I paste the path of a PNG file
    Then the file is staged without its path in the draft
    And the CLI stores the thumbnail in the terminal
    When I run "/detach"
    Then no file is staged

  Scenario: Ctrl+V stages the image on the clipboard
    Given the clipboard holds a PNG image
    And the CLI runs in a kitty terminal
    When I press Ctrl+V
    Then "image-1.png" is staged

  Scenario: Ctrl+V with no image on the clipboard says so and keeps the draft
    Given the clipboard holds no image
    And the CLI runs in a kitty terminal
    When I type "draft text"
    And I press Ctrl+V
    Then the CLI shows "The clipboard holds no image."
    And the draft still reads "draft text"
