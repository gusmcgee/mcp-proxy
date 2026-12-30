// Writes src/api.gen.ts from the backend's description of /api. With --check, it only says whether that's up to date.
// It stops at anything in the description that it doesn't know. Teach it here.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";

type Schema = {
  $ref?: string;
  type?: string | string[];
  enum?: unknown[];
  items?: Schema;
  properties?: Record<string, Schema>;
  required?: string[];
  description?: string;
};
type Content = { content?: { "application/json": { schema: Schema } } };
type Operation = {
  summary?: string;
  parameters?: { name: string; in: string; schema: Schema }[];
  requestBody?: Content;
  responses: Record<string, Content>;
};
type Description = { paths: Record<string, Record<string, Operation>>; components: { schemas: Record<string, Schema> } };

const SIMPLE: Record<string, string> = { string: "string", boolean: "boolean", integer: "number", number: "number", null: "null" };

function written(schema: Schema): string {
  if (schema.$ref) return schema.$ref.replace("#/components/schemas/", "");
  if (schema.enum) return schema.enum.map((value) => JSON.stringify(value)).join(" | ");
  const types = [schema.type].flat().map((type) => {
    if (type === "array" && schema.items) return `Array<${written(schema.items)}>`;
    if (type === "object" && schema.properties) return fields(schema.properties, schema.required);
    if (type && SIMPLE[type]) return SIMPLE[type];
    throw new Error(`write-api-types.ts doesn't know this yet: ${JSON.stringify(schema)}`);
  });
  return types.join(" | ");
}

function fields(all: Record<string, Schema>, required: string[] = []) {
  const lines = Object.entries(all).map(([name, schema]) => `${comment(schema.description, "  ")}  ${name}${required.includes(name) ? "" : "?"}: ${written(schema)};\n`);
  return `{\n${lines.join("")}}`;
}

function comment(text: string | undefined, indent: string) {
  return text ? `${indent}/** ${text} */\n` : "";
}

/** What a request needs, and what comes back when it works. */
function request({ parameters = [], requestBody, responses }: Operation) {
  const parts = parameters.map(({ name, in: place, schema }) => {
    if (place !== "path") throw new Error(`write-api-types.ts doesn't know parameters in the ${place} yet: ${name}`);
    return `${name}: ${written(schema)}`;
  });
  const path = parts.length > 0 ? `path: { ${parts.join("; ")} }; ` : "";
  const body = requestBody?.content ? `body: ${written(requestBody.content["application/json"].schema)}; ` : "";
  const works = Object.keys(responses).find((status) => status.startsWith("2"))!;
  const answer = responses[works]!.content?.["application/json"].schema;
  return `{ ${path}${body}answer: ${answer ? written(answer) : "undefined"} }`;
}

const cargo = ["run", "--quiet", "--locked", "--bin", "openapi"];
const description = JSON.parse(execFileSync("cargo", cargo, { cwd: `${import.meta.dirname}/../backend`, encoding: "utf8" })) as Description;

let text = "// Written by write-api-types.ts. Don't change it by hand.\n\n";
for (const [name, schema] of Object.entries(description.components.schemas)) {
  text += `${comment(schema.description, "")}export type ${name} = ${written(schema)};\n\n`;
}
text += "export type Requests = {\n";
for (const [path, operations] of Object.entries(description.paths)) {
  for (const [method, operation] of Object.entries(operations)) {
    text += `${comment(operation.summary, "  ")}  "${method.toUpperCase()} ${path}": ${request(operation)};\n`;
  }
}
text += "};\n";

const file = `${import.meta.dirname}/src/api.gen.ts`;
if (!process.argv.includes("--check")) writeFileSync(file, text);
else if (readFileSync(file, "utf8") !== text) {
  console.error("src/api.gen.ts doesn't match the backend. Run `node write-api-types.ts` in dashboard/.");
  process.exitCode = 1;
}
