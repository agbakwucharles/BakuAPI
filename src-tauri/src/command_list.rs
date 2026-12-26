// Shared by build.rs, which turns each entry into a permission, and by the capability test.
&[
    "pick_folder", "pick_file", "app_state", "settings_save", "layout_save", "globals_get", "globals_save", "workspace_create",
    "workspace_open", "workspace_load", "workspaces_list", "workspace_save", "workspace_remove", "secrets_missing", "item_add", "item_save",
    "item_move", "item_duplicate", "item_delete", "favorite_set", "environment_save", "environment_delete", "send", "cancel",
    "preview", "scripts_pending", "scripts_approve", "body_text", "body_base64", "body_save", "stream_open", "stream_send",
    "stream_close", "graphql_schema", "grpc_describe", "oauth_authorize", "oauth_status", "session_get", "session_clear", "history_list",
    "history_request", "history_delete", "run_preview", "data_file", "run_start", "runs_list", "run_get", "run_export",
    "mock_save", "mock_delete", "mock_routes", "mock_start", "mock_stop", "mocks_running", "import_read", "import_apply",
    "curl_parse", "export_bundle", "export_openapi", "codegen_make", "text_save", "spec_read", "spec_from_collection", "spec_delete", "spec_generate",
    "monitors_list", "monitor_save", "monitor_delete",
]
