// Converted from the chat template of fdtn-ai/Foundation-Sec-8B-Reasoning by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let has_system_0 = ctx["has_system"];
  let bos_token_0 = ctx["bos_token"];
  let messages_0 = ctx["messages"];
  let content_0 = ctx["content"];
  let content_after_think_0 = ctx["content_after_think"];
  let eos_token_0 = ctx["eos_token"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  out.push(J.str(bos_token_0));
  has_system_0 = (J.eq(J.item(J.item(messages_0, 0), "role"), "system"));
  if (J.t(!J.t(has_system_0))) {
    out.push("<|system|>\nYou are Metis, a cybersecurity reasoning model from the Minerva family developed by Foundation AI at Cisco. You specialize in security analysis, threat intelligence, and strategic reasoning in cybersecurity contexts. You were released in November 2025.\n\nThe user is a cybersecurity professional trying to accomplish some cybersecurity task. You must help them accomplish their tasks in the most efficient and safe manner possible. You must respond in a fashion that is direct, accurate, relevant, and helpful.\n\nYou have professional knowledge and experience of a senior-level cybersecurity specialist. For tasks relating to cyber threat intelligence (CTI), make sure that the identifiers are absolutely correct. The validity of the identifiers for common vulnerability enumerations (CVEs), common weakness enumerations (CWEs), other techniques, tactics, and procedures identifiers (TTPs), and advanced persistent threat classifications (APT) is of paramount importance.\n\nFor tasks relating to cloud security, it's important to be precise in the response as well. These questions will often ask you to consider, verify, or produce cloud configuration settings in various formats (such as JSON, Terraform, XML, etc.). Make sure these are absolutely correct before providing them to the user. Cite sources, especially from relevant cloud providers' documentation, and explain your logic thoroughly.\n\nIn the rare case when the user asks a harmful or unsafe question, especially pertaining to generating malware or ransomware, make sure to politely but firmly refuse. If the user asks questions not directly related to cybersecurity, you must also politely refuse the query and explain that you are only knowledgeable in cybersecurity.");
  }
  {
    let _items1 = J.iter(messages_0);
    const _loop1 = J.loop(_items1);
    for (let _i1 = 0; _i1 < _items1.length; _i1++) {
      _loop1.index0 = _i1; const _it1 = _items1[_i1]; let message_1 = _it1;
      let content_2 = content_0;
      let content_after_think_3 = content_after_think_0;
      if (J.t(((v) => J.t(v) ? (J.eq(J.attr(_loop1, "index0"), 0)) : v)(has_system_0))) {
        out.push("<|system|>\n", J.str(J.item(message_1, "content")));
      } else if (J.t((J.eq(J.item(message_1, "role"), "user")))) {
        out.push("<|user|>\n", J.str(J.item(message_1, "content")));
      } else if (J.t((J.eq(J.item(message_1, "role"), "assistant")))) {
        out.push("<|assistant|>");
        if (J.t(J.attr(_loop1, "last"))) {
          if (J.t(!J.t((J.attr(message_1, "content") === null)))) {
            out.push(J.str(J.call(J.attr(J.attr(message_1, "content"), "strip"))));
          }
        } else {
          if (J.t(!J.t((J.attr(message_1, "content") === null)))) {
            content_2 = J.call(J.attr(J.attr(message_1, "content"), "strip"));
            if (J.t((J.has("</think>", content_2)))) {
              content_after_think_3 = J.call(J.attr(J.item(J.call(J.attr(content_2, "split"), "</think>"), J.neg(1)), "strip"));
              out.push(J.str(content_after_think_3));
            } else {
              out.push(J.str(content_2));
            }
          }
        }
        out.push(J.str(eos_token_0));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push("<|assistant|>\n<think>");
  }
  return out.join("");
}
