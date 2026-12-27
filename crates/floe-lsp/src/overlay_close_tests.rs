#[tokio::test]
async fn dependency_close_blocks_importer_requests_until_disk_snapshot() {
    use std::task::Poll;
    use tower_lsp::LanguageServer;

    let (server, mut wire, transport) = scheduling_server().await;
    let (dir, main) = scheduling_project();
    let dependency = Url::from_file_path(dir.path().join("dep.fl")).unwrap();
    std::fs::write(dir.path().join("dep.fl"), "export fn value(): number { 1 }").unwrap();
    server.edit_document(dependency.clone(), "export fn value(): string { \"overlay\" }", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    server.edit_document(main.clone(), "import { value } from \"./dep\"\nconst answer = value()", 1, true).await;
    scheduling_diagnostic(&mut wire).await;
    let project = server.inputs.lock().await.open[&main].project.clone();
    let (reached, resume) = scheduling_pause(&project).await;
    let closing = {
        let server = server.clone();
        tokio::spawn(async move { server.forget_document(&dependency).await })
    };
    reached.await.unwrap();
    let mut hover = Box::pin(server.hover(serde_json::from_value(serde_json::json!({
        "textDocument": { "uri": main }, "position": { "line": 0, "character": 10 }
    })).unwrap()));
    std::future::poll_fn(|cx| {
        assert!(hover.as_mut().poll(cx).is_pending(), "importer request returned the closed overlay snapshot");
        Poll::Ready(())
    }).await;
    resume.send(()).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        closing.await.unwrap();
        let answer = hover.await.unwrap();
        assert!(serde_json::to_string(&answer).unwrap().contains("number"), "{answer:?}");
    }).await.expect("importer request stranded after dependency close");
    transport.abort();
}
