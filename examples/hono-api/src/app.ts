import { Hono } from "hono";
import { taskTitle } from "./domain.js";
import { build } from "./main.js";
import type { TaskRepository } from "./tasks.js";

export function createApp(tasks: TaskRepository) {
  const app = new Hono();
  app.route("/", build());

  app.post("/tasks", async (c) => {
    let input: unknown;
    try {
      input = await c.req.json<unknown>();
    } catch (error) {
      if (error instanceof SyntaxError) return c.json({ error: "InvalidJson" }, 400);
      throw error;
    }
    const title = taskTitle(input);
    if (!title.ok) return c.json({ error: title.error.__tag }, 422);

    const task = tasks.create(title.value);
    if (!task) return c.json({ error: "DuplicateTitle" }, 409);
    c.header("Location", `/tasks/${task.id}`);
    return c.json(task, 201);
  });

  app.get("/tasks/:id", (c) => {
    const task = tasks.find(c.req.param("id"));
    return task ? c.json(task) : c.json({ error: "NotFound" }, 404);
  });
  return app;
}
