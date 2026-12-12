"use strict_tokens";
import { Qwen3Instruct2507 } from "../qwen/qwen3_2507.tsx";
import { textTurns, publisherState } from "./input.tsx";
export function Qwen3App({ children, system = "Use the available tools to interact with the app.", keep_replies = false }) {
  const input = templateInput(children, system, true);
  const format = (messages, generate) => <Qwen3Instruct2507 messages={messages} tools={input.tools} add_generation_prompt={generate}/>;
  const state = publisherState(textTurns(input.turns), keep_replies, (messages, generate) => textContent(format(messages, generate)), [input.tools], {stops: [tok.im_end.text, tok.endoftext.text], allowed: null});
  const turns = state.given;
  return [format(turns, true),
          <span label="protocol" publisher={state.publisher} syntax="hermes" stop={[tok.im_end.id, tok.endoftext.id]} in_think={false}/>];
}
