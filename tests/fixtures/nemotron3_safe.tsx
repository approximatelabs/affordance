"use safe_text";
// Nemotron 3's format in a program with safe text, for tests/middle.rs.
import { Nemotron3 } from "../../views/nemotron/nemotron3.tsx";
export default function Main({ messages = [], add_generation_prompt }) {
  return <Nemotron3 messages={messages} add_generation_prompt={add_generation_prompt}/>;
}
