CREATE TABLE products (id INT PRIMARY KEY, name VARCHAR(100) NOT NULL, cents INT NOT NULL);
CREATE TABLE cart_lines (cart VARCHAR(32) NOT NULL, product INT NOT NULL, quantity INT NOT NULL, PRIMARY KEY (cart, product));
CREATE TABLE orders (id INT AUTO_INCREMENT PRIMARY KEY, cart VARCHAR(32) NOT NULL, cents INT NOT NULL, state VARCHAR(10) NOT NULL, payment VARCHAR(64));
INSERT INTO products VALUES (1, 'Map of the Harz', 1290), (2, 'Compass', 2450);
INSERT INTO cart_lines VALUES ('demo', 1, 2), ('demo', 2, 1);
