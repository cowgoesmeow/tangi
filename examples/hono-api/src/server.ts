import { serve } from "@hono/node-server";
import { createApp } from "./app.js";
import { openTasks } from "./tasks.js";

const tasks = openTasks(process.env.TASK_DB ?? ":memory:");
const app = createApp(tasks);
const hostname = "127.0.0.1";
const port = Number(process.env.PORT ?? 3000);
const server = serve({ fetch: app.fetch, hostname, port }, (address) => {
  console.log(`http://${hostname}:${address.port}`);
});

function stop() {
  server.close(() => tasks.close());
}
process.once("SIGINT", stop);
process.once("SIGTERM", stop);
