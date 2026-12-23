# @NAME@

```
composer install
cp .env.example .env
php artisan key:generate
php artisan migrate
php artisan serve
```

The page is in `resources/views/welcome.blade.php`.

On a server the app needs its key once:

```
php artisan key:generate --show
azproxy set --site @HOST@ --secret APP_KEY
```

`artisan`, `bootstrap/`, `public/` and `database/migrations/` follow the starter of Laravel (MIT License, Copyright (c) Taylor Otwell).
