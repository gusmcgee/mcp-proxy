import { randomBytes } from "node:crypto";
import { setTimeout } from "node:timers/promises";
import {
  acceptedContent,
  createRequestStateCodec,
  type ElicitRequestFormParams,
  fromJsonSchema,
  inputRequired,
  type InputRequests,
  type McpServer,
  MissingRequiredClientCapabilityError,
  type ServerContext,
} from "@modelcontextprotocol/server";
import { z } from "zod";

export const signedState = createRequestStateCodec<string>({ key: randomBytes(32) });

const RED_PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";
const SILENCE = "UklGRiQAAABXQVZFZm10IBAAAAABAAEARKwAAIhYAQACABAAZGF0YQAAAAA=";

const EVERYTHING_FROM_JSON_SCHEMA = {
  $schema: "https://json-schema.org/draft/2020-12/schema",
  type: "object" as const,
  $defs: {
    address: {
      $anchor: "addressDef",
      type: "object",
      properties: { street: { type: "string" }, city: { type: "string" } },
    },
  },
  properties: {
    name: { type: "string" },
    address: { $ref: "#/$defs/address" },
    contactMethod: { type: "string", enum: ["phone", "email"] },
    phone: { type: "string" },
    email: { type: "string" },
  },
  allOf: [{ anyOf: [{ required: ["phone"] }, { required: ["email"] }] }],
  if: { properties: { contactMethod: { const: "phone" } }, required: ["contactMethod"] },
  then: { required: ["phone"] },
  else: { required: ["email"] },
  additionalProperties: false,
};

const DEFAULTS: ElicitRequestFormParams["requestedSchema"] = {
  type: "object",
  properties: {
    name: { type: "string", default: "John Doe" },
    age: { type: "integer", default: 30 },
    score: { type: "number", default: 95.5 },
    status: { type: "string", enum: ["active", "inactive", "pending"], default: "active" },
    verified: { type: "boolean", default: true },
  },
};

const three = ["First", "Second", "Third"].map((title, i) => ({ const: `value${i + 1}`, title }));
const CHOICES: ElicitRequestFormParams["requestedSchema"] = {
  type: "object",
  properties: {
    untitledSingle: { type: "string", enum: ["option1", "option2", "option3"] },
    titledSingle: { type: "string", oneOf: three },
    legacyEnum: { type: "string", enum: ["opt1", "opt2", "opt3"], enumNames: ["One", "Two", "Three"] },
    untitledMulti: { type: "array", items: { type: "string", enum: ["option1", "option2", "option3"] } },
    titledMulti: { type: "array", items: { anyOf: three } },
  },
};

const text = (text: string) => ({ type: "text" as const, text });
const image = { type: "image" as const, data: RED_PIXEL, mimeType: "image/png" };
const resource = (uri: string, mimeType: string, text: string) => ({
  type: "resource" as const,
  resource: { uri, mimeType, text },
});
const NAME_AND_ADDRESS: ElicitRequestFormParams["requestedSchema"] = {
  type: "object",
  properties: { username: { type: "string" }, email: { type: "string" } },
  required: ["username", "email"],
};
const reply = (said: string) => ({ content: [text(said)] });

async function reportsProgress({ mcpReq }: ServerContext) {
  const progressToken = mcpReq._meta?.progressToken;
  for (const progress of [0, 50, 100]) {
    if (progressToken !== undefined) {
      await mcpReq.notify({ method: "notifications/progress", params: { progressToken, progress, total: 100 } });
    }
    await setTimeout(50);
  }
  return reply("Done");
}

export function addOfficialTools(server: McpServer, asksWhileItRuns: boolean) {
  const add = (name: string, answer: (context: ServerContext) => any) =>
    server.registerTool(
      name,
      { description: `The official tests call ${name}`, inputSchema: z.object({}) },
      (_, context) => answer(context),
    );
  add("test_simple_text", () => reply("This is a simple text response for testing."));
  add("test_image_content", () => ({ content: [image] }));
  add("test_audio_content", () => ({ content: [{ type: "audio", data: SILENCE, mimeType: "audio/wav" }] }));
  add("test_embedded_resource", () => ({
    content: [resource("test://embedded-resource", "text/plain", "This is an embedded resource content.")],
  }));
  add("test_multiple_content_types", () => ({
    content: [
      text("Multiple content types test:"),
      image,
      resource("test://mixed-content-resource", "application/json", '{"test":"data","value":123}'),
    ],
  }));
  add("test_error_handling", () => ({
    ...reply("This tool intentionally returns an error for testing"),
    isError: true,
  }));
  add("test_tool_with_progress", reportsProgress);
  add("test_reconnection", () => reply("Done"));
  server.registerTool(
    "json_schema_2020_12_tool",
    {
      description: "Tool with JSON Schema 2020-12 features",
      inputSchema: fromJsonSchema(EVERYTHING_FROM_JSON_SCHEMA),
    },
    () => reply("Done"),
  );
  const region = z.string().meta({ "x-mcp-header": "Region" });
  server.registerTool(
    "test_region",
    { description: "Takes an argument that is also sent as a header", inputSchema: z.object({ region }) },
    ({ region }) => reply(region),
  );
  if (asksWhileItRuns) addToolsThatAskWhileTheyRun(server);
  else addToolsThatAskInTheirAnswer(server, add);
}

type Add = (name: string, answer: (context: ServerContext) => any) => void;

const ASKING = [
  ["test_elicitation", NAME_AND_ADDRESS],
  ["test_elicitation_sep1034_defaults", DEFAULTS],
  ["test_elicitation_sep1330_enums", CHOICES],
] as const;
const MESSAGE = z.object({ message: z.string().default("Please choose") });
const heard = (action: string, content: unknown) =>
  reply(`User response: action=${action}, content=${JSON.stringify(content)}`);

function addToolsThatAskWhileTheyRun(server: McpServer) {
  for (const [name, requestedSchema] of ASKING) {
    const about = { description: "Asks with a form while it runs", inputSchema: MESSAGE };
    server.registerTool(name, about, async ({ message }, { mcpReq }) => {
      const { action, content } = await mcpReq.elicitInput({ message, requestedSchema });
      return heard(action, content);
    });
  }
}

function addToolsThatAskInTheirAnswer(server: McpServer, add: Add) {
  for (const [name, requestedSchema] of ASKING) {
    const about = { description: "Asks with a form in its answer", inputSchema: MESSAGE };
    server.registerTool(name, about, ({ message }, { mcpReq }) => {
      const answer = mcpReq.inputResponses?.form as { action: string; content?: unknown } | undefined;
      if (answer) return heard(answer.action, answer.content);
      return inputRequired({ inputRequests: { form: inputRequired.elicit({ message, requestedSchema }) } });
    });
  }
  const form = (message: string, requestedSchema: z.ZodObject) => inputRequired.elicit({ message, requestedSchema });
  const name = z.object({ name: z.string() });
  const color = z.object({ color: z.string() });
  const ok = z.object({ ok: z.boolean() });
  const askForTheName = () => inputRequired({ inputRequests: { user_name: form("What is your name?", name) } });
  const greet = ({ mcpReq }: ServerContext) => {
    const given = acceptedContent(mcpReq.inputResponses, "user_name", name);
    return given ? reply(`Hello, ${given.name}!`) : askForTheName();
  };
  const confirm = async ({ mcpReq }: ServerContext) =>
    mcpReq.inputResponses && mcpReq.requestState() === "asked"
      ? reply("state-ok")
      : inputRequired({
          inputRequests: { confirm: form("Please confirm", ok) },
          requestState: await signedState.mint("asked"),
        });
  add("test_input_required_result_elicitation", greet);
  add("test_streaming_elicitation", greet);
  add("test_input_required_result_request_state", confirm);
  add("test_input_required_result_tampered_state", confirm);
  add("test_input_required_result_multi_round", async ({ mcpReq }) => {
    const answered = mcpReq.inputResponses && mcpReq.requestState();
    if (answered === "second") return reply("Done");
    const inputRequests: InputRequests = answered
      ? { step2: form("Step 2: What is your favorite color?", color) }
      : { step1: form("Step 1: What is your name?", name) };
    return inputRequired({ inputRequests, requestState: await signedState.mint(answered ? "second" : "first") });
  });
  add("test_missing_capability", () => {
    throw new MissingRequiredClientCapabilityError({ requiredCapabilities: { sampling: {} } });
  });
  add("test_logging_tool", async ({ mcpReq }) => {
    await mcpReq.log("info", "Working");
    return reply("Done");
  });
}
