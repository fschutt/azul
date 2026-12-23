# @NAME@

```
mkdir -p db uploads
export WP_HOME=http://127.0.0.1:8000 WP_DB_DIR="$PWD/db" WP_UPLOADS_DIR="$PWD/uploads" WP_SECRET=only-on-this-computer
php -S 127.0.0.1:8000 -t app
```

The themes and plugins are in `app/wp-content`.
