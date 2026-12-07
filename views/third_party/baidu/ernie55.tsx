// Prompt text from ERNIE 5.5's Python renderer (encoding_ernie.py), copied verbatim.
// Notice: ./NOTICE.md
"use strict_tokens";
// The system block's headings for the agent storage and for behaviour examples.
const ERNIE55_AGENT_STORAGE = "\n【agent storage】记录额外的信息，包含但不限于用户画像、长期记忆内容等。\n";
const ERNIE55_EXAMPLES = "\n【行为例子】列举了一些情况下的行为逻辑供你参考。\n";

export { ERNIE55_AGENT_STORAGE, ERNIE55_EXAMPLES };
