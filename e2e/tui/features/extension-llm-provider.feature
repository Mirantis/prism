Feature: Extension LLM provider
  As an operator I want LLM_PROVIDER to name an extension's provider, and the
  agent to answer through it once the extension is installed. The example
  `openai-chat` extension speaks the OpenAI Chat Completions API, here at
  Bedrock's OpenAI-compatible endpoint.

  Scenario: Answers a chat turn through an extension's LLM provider
    When I install the openai-chat example with "prism extension install"
    Then the command prints "Installed openai-chat 0.1.0 (loaded)" and exits 0
    When I send the prompt "What is 17 plus 25? Reply with the number only."
    Then the agent reply contains "42"
    And the startup log reports provider "extension:openai-compatible"
