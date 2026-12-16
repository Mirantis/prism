Feature: llama.cpp provider
  As an operator I want to run Prism with LLM_PROVIDER=llama-cpp
  so the agent works against a local or self-hosted llama-server

  Scenario: Boots with llama-cpp and discovers the context window from /props
    Then the startup log reports provider "llama-cpp" routing "direct"
    And the llm-provider endpoint reports "llama-cpp" with no missing settings
    And llama-server received the startup model and props probes

  Scenario: Completes a chat and tool exchange and reports the discovered context window
    When I send the prompt "Run a quick shell check"
    Then the agent reply contains "LLAMA_TOOL_OK"
    And the threads endpoint reports a 32768-token context window
    And the status bar shows a context percentage

  Scenario: Recovers from a llama-server context overflow error by compacting the thread
    Given a prior exchange is in the conversation
    When I send the prompt "TRIGGER_OVERFLOW"
    Then the thread stores a compaction summary
    And a follow-up prompt "AFTER_OVERFLOW" receives "OVERFLOW_RECOVERED"

  Scenario: Folds the model's thinking above each reply and Ctrl+O opens it
    Given a reply that thought and ran a shell command is in the conversation
    When I send the prompt "THINK_ONLY"
    Then the newest reply shows a folded thinking row and the footer reads "ctrl+o show thinking"
    When I press Ctrl+O
    Then the newest reply's thinking is shown and the footer reads "ctrl+o details"
    When I press Ctrl+O again
    Then the earlier reply's command is shown, the newest thinking is folded, and the footer reads "ctrl+o collapse"
    When I press Ctrl+O a third time
    Then every detail is folded, the footer reads "ctrl+o show thinking", and the composer is empty
