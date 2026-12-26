import { buildClientSchema, getNamedType, isEnumType, isInputObjectType, isInterfaceType, isObjectType, isUnionType, parse, printSchema, type GraphQLSchema, type IntrospectionQuery } from "graphql";

export function toSchema(data: unknown): GraphQLSchema {
  const d = data as { data?: IntrospectionQuery; __schema?: unknown };
  return buildClientSchema((d.data ?? d) as IntrospectionQuery);
}
export const sdl = (s: GraphQLSchema) => printSchema(s);
/** Names of the operations in a document, empty while it cannot be read. */
export function operations(query: string): string[] {
  try {
    return parse(query.replace(/\{\{[^}]*\}\}/g, "0")).definitions.flatMap((d) => (d.kind === "OperationDefinition" && d.name ? [d.name.value] : []));
  } catch {
    return [];
  }
}
export interface TypeInfo {
  name: string;
  kind: string;
  description: string;
  fields: { name: string; type: string; target: string; description: string; deprecated: string; args: { name: string; type: string; target: string; description: string }[] }[];
  values: { name: string; description: string }[];
  members: string[];
}
export function describeType(s: GraphQLSchema, name: string): TypeInfo | null {
  const t = s.getType(name);
  if (!t) return null;
  const out: TypeInfo = { name, kind: "scalar", description: t.description ?? "", fields: [], values: [], members: [] };
  if (isObjectType(t) || isInterfaceType(t)) {
    out.kind = isObjectType(t) ? "type" : "interface";
    out.fields = Object.values(t.getFields()).map((f) => ({ name: f.name, type: String(f.type), target: getNamedType(f.type).name, description: f.description ?? "", deprecated: f.deprecationReason ?? "", args: f.args.map((a) => ({ name: a.name, type: String(a.type), target: getNamedType(a.type).name, description: a.description ?? "" })) }));
  } else if (isInputObjectType(t)) {
    out.kind = "input";
    out.fields = Object.values(t.getFields()).map((f) => ({ name: f.name, type: String(f.type), target: getNamedType(f.type).name, description: f.description ?? "", deprecated: f.deprecationReason ?? "", args: [] }));
  } else if (isEnumType(t)) {
    out.kind = "enum";
    out.values = t.getValues().map((v) => ({ name: v.name, description: v.description ?? "" }));
  } else if (isUnionType(t)) {
    out.kind = "union";
    out.members = t.getTypes().map((m) => m.name);
  }
  return out;
}
export const roots = (s: GraphQLSchema) => [s.getQueryType(), s.getMutationType(), s.getSubscriptionType()].flatMap((t) => (t ? [t.name] : []));
export const typeNames = (s: GraphQLSchema) => Object.keys(s.getTypeMap()).filter((n) => !n.startsWith("__")).sort();
