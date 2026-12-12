"use strict_tokens";
import { publisherState } from "./input.tsx";
import { MiMoV25 } from "../mimo/mimo.tsx";
export function MiMo25App({ children, system = "Use the available tools to interact with the app.", enable_thinking = false, keep_replies = false }) {
  const input = templateInput(children, system, true);
  const format = (messages, generate) => <MiMoV25 messages={messages} tools={input.tools} add_generation_prompt={generate} enable_thinking={enable_thinking}/>;
  const state = publisherState(input.turns, keep_replies, (messages, generate) => { const content = format(messages, generate); return {text: textContent(content), content}; }, [input.tools, enable_thinking], {stops: [tok.im_end.id, tok.endoftext.id], refuse: [tok.image_pad.id, tok.audio_pad.id, tok.video_pad.id]});
  const turns = state.given;
  return [format(turns, true),
          <span label="protocol" publisher={state.publisher} syntax="xml" stop={[tok.im_end.id, tok.endoftext.id]} in_think={false}/>];
}
