// A chat whose whole conversation is its log, with nothing on its screen, for tests/any_model.rs.
import { ModelContext } from "../../views/lib/model.tsx";
export default function Main({ log = [] }) {
  return <ModelContext log={log} strategy="unrolled"/>;
}
