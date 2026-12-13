"use strict_tokens";
import { Nemotron3 } from "../nemotron/nemotron3.tsx";
import { textTurns, publisherState, laidOut, thinkingOf } from "./input.tsx";
export function Nemotron3App({ children, system = "Use the available tools to interact with the app.", enable_thinking = false, keep_replies = false }) {
  const input = templateInput(children, system, true);
  const format = (messages, generate) => <Nemotron3 messages={messages} tools={input.tools} add_generation_prompt={generate} enable_thinking={enable_thinking}/>;
  const state = publisherState(textTurns(input.turns), keep_replies, laidOut(format), {stops: [tok.im_end.id], refuse: []});
  const turns = state.given;
  return [format(turns, true),
          <span label="protocol" publisher={state.publisher} {...thinkingOf(state)} syntax="xml" stop={[tok.im_end.id]} in_think={enable_thinking}/>];
}
