import type { Known } from "./vars";

export const describe = (v: Known | undefined) => (!v ? "This variable is not defined here" : `${v.source}: ${v.secret ? "secret value" : v.value || "(empty)"}`);
