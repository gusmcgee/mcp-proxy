# Placeholder app

A tiny web page the build pipeline is tried on. It gets deleted when the real app starts.

## Rules

1. The page has one text box and one button, **Count words**. There is nothing else to press.
2. A word is anything between spaces, tabs or line breaks.
3. The app does only what this file says. A useful extra is still an extra.
4. The running total can be read only with the key, even on the same machine.
5. The key never appears in the log, on the page or in any answer.
6. The app remembers only the running total, never the text.

## Examples

Each one is a test in `tests/examples.rs`. The ones in `not-built-yet.txt` are approved but not built.

| Test | When | Then |
|---|---|---|
| `three_words` | I type "one two three" and press **Count words** | the page says "3 words" |
| `one_word` | I type "hello" and press **Count words** | the page says "1 word" |
| `total_adds_up` | I count three words, then one, then ask for the total with the key | I get 4 |
| `total_needs_the_key` | I ask for the total with no key or a wrong one | I'm refused |
| `empty_box` | I press **Count words** with nothing typed | the page says "Type something first" |
