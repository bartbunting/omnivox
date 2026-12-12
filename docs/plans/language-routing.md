# Language-aware voice selection

Desktop Omnivox and Emacsvox implement explicit reading-language requests.
You can save preferred physical voices for each language, specify the order of
exact tags and broader ranges, and choose how reading responds when the list is
exhausted. Select the language for one buffer or save a foreground reading
default. Ordinary notifications keep their usual voices.

The [version 8 presentation contract](../protocols/presentation-timeline.md#reading-language-version-8)
defines matching, pinning, retry, exhaustion and reporting. The request contains
the policy snapshot, so other buffers, queued presentations and exact auditions
keep their own settings. Earlier workers use the client's configured exhaustion
action. The [local engine configuration](../reference/engine-configuration.md#language-selection)
continues to govern engine eligibility.

## Remaining work

- Apply explicit document or span language to mixed-language text.
- Evaluate automatic detection for short text, with confidence and manual overrides.
- Qualify language selection on the iPhone audition worker before advertising it.
- Assess descriptors for multilingual voices or engines that need a language
  argument during synthesis. The current increment selects a physical voice
  from its advertised language.
