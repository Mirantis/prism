Feature: The agent's computer in the browser
  As a user I want my agent's computer beside the chat, so I can watch it work, help it,
  and show it my own screen while we talk

  Background:
    Given I am logged in
    And I have a personal agent

  Scenario: A call from the chat is shown my screen, and given a recording of it
    Given the runtime can give the agent a computer
    And I open a fresh chat with a screen of mine to share
    And the voice model has heard nothing yet
    When I start a voice chat from the chat header
    Then the chat shows the call is live
    When I share my screen in the call
    Then the call hears that I started sharing my screen
    Given the voice model's next answer looks at my screen
    Then the voice model got a picture of my screen back
    When the voice model answers
    And I stop sharing my screen
    Then the call hears that I stopped sharing my screen
    # The microphone is open in a call from the chat, so the silence below is the recording
    # taking it rather than a mute: the agent must not answer over a demonstration.
    When I record my screen for a few seconds
    Then the voice model hears nothing while the recording runs
    When I stop the recording
    Then the voice model is given my screen and my voice from the recording
    When I end the voice chat
    Then the voice model has no session open

  Scenario: A link to the computer opens it, or its help request, in the chat
    Given the runtime can give the agent a computer
    And I open a fresh chat
    When I open the link to the computer
    Then the computer opens beside the chat
    Given the voice model has heard nothing yet
    And the voice model's next answer asks me for help with the computer
    When I start a voice chat from the chat header
    Then the chat shows the call is live
    And the chat shows the call's help request
    When I open the help request's link in another tab
    Then the help request opens beside its conversation
    When I open the computer beside another conversation
    Then the computer panel lists the help request, with a link to its conversation
    When I end the voice chat
    Then the voice model has no session open

  Scenario: The chat shows the computer while Prism works on it
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I ask Prism to read the public notes using its computer
    Then the chat shows the computer's live screen in a card
    When I open the computer from the card
    Then the computer opens beside the chat, and the card leaves the screen to it
    When I close the computer panel
    Then keyboard focus goes back to the chat
    And Prism reports the public notes, and the card goes once it is done
    When I show the computer from the chat header
    Then the computer and the chat sit side by side
    When I take control in the computer panel
    Then Esc hands the computer back from the panel
    When the window is too narrow for the chat beside the computer
    Then the computer covers the window

  Scenario: A blocked sign-in allows independent work and resumes after user help
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I ask Prism to read my inbox and the public notes using its computer
    Then Prism requests computer help and reports the public notes
    Then the live computer opens beside the chat
    And the help request's link opens the same help beside the screen
    And I can close and reopen the computer panel
    And I can resize the computer panel
    And I can enlarge the chat computer to fullscreen
    And I can close and reopen the panel after control loses focus
    When I sign in through the live computer
    Then Prism continues the original conversation and reports the inbox

  Scenario: A help request stops Prism, and the password typed for it is cleared
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I ask Prism to read my inbox using its computer
    Then Prism requests computer help
    When I open the help request's link
    And I take control for the help request and type a password
    Then Prism is stopped, and a question in another chat goes unanswered
    When I hand the computer back without signing in
    Then the password I typed is gone, and Prism answers the waiting question

  Scenario: Prism asks for a sign-in and I answer it in the chat
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I ask Prism to read my mail using its computer
    Then Prism asks for the sign-in in the chat, with a box for it
    When I fill in the username and password and submit
    Then the website has both of them, and Prism reports the mail

  Scenario: A sign-in asked over two screens is answered from the same box
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I ask Prism to read my files, whose sign-in asks in two screens
    Then Prism asks for the sign-in in the chat, with a box for it
    When I fill in the username and password and submit
    Then the website has both, one screen after the other, and Prism reports the files

  Scenario: Prism signs in again through a live single sign-on without asking me
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I ask Prism to check my expenses using its computer
    Then Prism signs in through single sign-on and reports the expenses, without asking me

  Scenario: Prism picks my listed account, then asks me for the password alone
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I ask Prism to read my calendar using its computer
    Then Prism picks my account and asks for the password alone, in a box in the chat
    When I fill in the password and submit
    Then the website has the password, and Prism reports the calendar

  Scenario: Human control pauses queued work and survives closing the viewer
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I take control of the computer beside a chat and open another viewer
    Then the other viewer can watch but cannot take control
    When I ask for the public notes in a chat while I have control
    Then the chat shows that it is waiting for the computer
    And an invalid help continuation keeps my control and the chat waiting
    When I close the controlling viewer and continue from the other viewer
    Then the queued chat reports the public notes

  Scenario: Dismissing sign-in help updates the next conversation turn
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I ask Prism to read my inbox and the public notes using its computer
    Then Prism requests computer help and reports the public notes
    When I dismiss the sign-in request and ask about pending computer help
    Then Prism confirms the sign-in request is closed

  Scenario: A desktop click saves the confirmation on the active tab
    Given the runtime can give the agent a computer
    And a website with a sign-in page and public notes
    When I ask Prism to prepare a report on its desktop
    Then the saved click includes the report confirmation

  Scenario: A call from the chat uses the computer, and the chat shows it working
    Given the runtime can give the agent a computer
    And I open a fresh chat
    And the voice model has heard nothing yet
    And the voice model's next answer moves the computer's pointer
    When I start a voice chat from the chat header
    Then the chat shows the call is live
    And the call offers the agent its computer and my own screen
    And the voice model got the moved pointer back
    And the chat shows the computer card while the call holds the computer
    When the voice model answers
    Then the card goes once the agent has answered
    When I end the voice chat
    Then the voice model has no session open

  Scenario: A call from the chat asks for help in the chat and hears when I finish
    Given the runtime can give the agent a computer
    And I open a fresh chat
    And the voice model has heard nothing yet
    And the voice model's next answer asks me for help with the computer
    When I start a voice chat from the chat header
    Then the chat shows the call is live
    And the chat shows the call's help request
    When I finish helping from the chat
    Then the call hears that I finished helping
    When I end the voice chat
    Then the voice model has no session open

  Scenario: Dismissing a call's help request in the chat tells the call
    Given the runtime can give the agent a computer
    And I open a fresh chat
    And the voice model has heard nothing yet
    And the voice model's next answer asks me for help with the computer
    When I start a voice chat from the chat header
    Then the chat shows the call is live
    And the chat shows the call's help request
    When I dismiss the help request from the chat
    Then the call hears that I dismissed the help request
    And the call is still live
    When I end the voice chat
    Then the voice model has no session open

  Scenario: Stop ends the computer task in a call from the chat, and the call goes on
    Given the runtime can give the agent a computer
    And I open a fresh chat
    And the voice model has heard nothing yet
    And the voice model's next answer moves the computer's pointer
    When I start a voice chat from the chat header
    Then the chat shows the call is live
    And the voice model got the moved pointer back
    And the chat shows the computer card while the call holds the computer
    When I stop the computer task from the panel
    Then the call hears that I stopped the computer task
    And the chat shows no computer card
    When the stopped answer moves the computer's pointer again
    Then the computer refused the stopped answer's move
    And the chat shows no computer card
    And the call is still live
    When the voice model answers
    And the voice model's next answer moves the computer's pointer
    Then the voice model got the pointer moved for the new request
    And the chat shows the computer card while the call holds the computer
    When I end the voice chat
    Then the voice model has no session open
